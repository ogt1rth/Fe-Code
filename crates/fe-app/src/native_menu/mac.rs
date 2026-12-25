//! Main-thread AppKit bridge. Keep Winit's existing application/Services
//! menu, append only Fe Code's own workbench menus, and queue bounded typed
//! commands for the normal egui App frame instead of reentering App from
//! Objective-C. No global hooks, scripting, or touching another application.
use super::*;
use objc2::{declare_class,msg_send_id,mutability,sel,ClassType,DeclaredClass,rc::Retained};
use objc2_app_kit::{NSApplication,NSMenu,NSMenuItem};
use objc2_foundation::{MainThreadMarker,NSObject,NSObjectProtocol,NSString};
use std::cell::RefCell;

struct QueuedClick { index:usize, stamp:Stamp }

struct TargetIvars {
    context:egui::Context,
    queue:RefCell<Option<QueuedClick>>,
    displayed:RefCell<Option<Stamp>>,
    item_count:usize,
}
declare_class!(
    struct MenuTarget;
    unsafe impl ClassType for MenuTarget {
        type Super=NSObject;
        type Mutability=mutability::MainThreadOnly;
        const NAME:&'static str="FeCodeWorkbenchMenuTarget";
    }
    impl DeclaredClass for MenuTarget {type Ivars=TargetIvars;}
    unsafe impl NSObjectProtocol for MenuTarget {}
    unsafe impl MenuTarget {
        #[method(feCodeWorkbenchMenuAction:)]
        fn workbench_menu_action(&self,sender:&NSMenuItem){
            // SAFETY: AppKit invokes this selector on the main thread with
            // an NSMenuItem from our retained menus. Recheck bounds/enabled;
            // no App pointer, arbitrary selector, or reentrant editor state.
            let raw=unsafe { if !sender.isEnabled(){return;} sender.tag() };
            let Ok(index)=usize::try_from(raw)else{return;};
            let state=self.ivars();
            if index>=state.item_count{return;}
            let Some(stamp)=state.displayed.try_borrow().ok().and_then(|visible|visible.clone())else{return;};
            let Ok(mut queue)=state.queue.try_borrow_mut()else{return;};
            if queue.is_none()&&!stamp.context.blocked {
                *queue=Some(QueuedClick{index,stamp});
                drop(queue);state.context.request_repaint();
            }
        }
    }
);
impl MenuTarget {
    fn new(mtm:MainThreadMarker,ctx:&egui::Context,item_count:usize)->Retained<Self>{
        let this=mtm.alloc().set_ivars(TargetIvars{context:ctx.clone(),queue:RefCell::new(None),displayed:RefCell::new(None),item_count});
        // SAFETY: allocated Objective-C instance with its initialized ivars,
        // standard NSObject initialization on the main thread.
        unsafe {msg_send_id![super(this),init]}
    }
}
struct NativeItem {
    spec:Item,
    item:Retained<NSMenuItem>,
    enabled:bool,
}
struct NativeTop {
    item:Retained<NSMenuItem>,
    #[cfg(feature="gui-smoke")]
    spec:&'static Menu,
    #[cfg(feature="gui-smoke")]
    submenu:Retained<NSMenu>,
}
struct NativeMenu {
    menubar:Retained<NSMenu>,
    target:Retained<MenuTarget>,
    tops:Vec<NativeTop>,
    items:Vec<NativeItem>,
}
impl NativeMenu {
    fn install(ctx:&egui::Context)->Result<Self,String>{
        let mtm=MainThreadMarker::new().ok_or("Native menus require the AppKit main thread.")?;
        let app=NSApplication::sharedApplication(mtm);
        // SAFETY: read the already-created app's menu on the main thread.
        // Keep Winit's App menu intact instead of replacing the global menu.
        let menubar=unsafe {app.mainMenu()}.ok_or("Waiting for the native application menu.")?;
        let count=unsafe {menubar.numberOfItems()};
        if count<1{return Err("Waiting for the native application menu.".into());}
        // Refuse duplicate custom menus rather than accidentally inserting
        // twice on a recreated eframe instance. Existing unrelated items
        // are preserved and never modified by Fe Code.
        for index in 0..count{
            if let Some(item)=unsafe {menubar.itemAtIndex(index)} {
                // SAFETY: item came from the retained current application
                // menubar on the checked AppKit main thread; read only.
                if let Some(menu)=unsafe {item.submenu()}{
                    let title=unsafe {menu.title()}.to_string();
                    if MENUS.iter().any(|spec|spec.label==title){return Err("Workbench menu already exists.".into());}
                }
            }
        }
        let item_count=MENUS.iter().flat_map(|menu|menu.rows.iter()).filter(|row|matches!(row,Row::Item(_))).count();
        let target=MenuTarget::new(mtm,ctx,item_count);
        let mut items=Vec::with_capacity(item_count);let mut tops=Vec::with_capacity(MENUS.len());
        for spec in MENUS{
            let submenu=NSMenu::new(mtm);
            let top=NSMenuItem::new(mtm);
            // SAFETY: all these items are newly created and exclusively
            // owned by this main-thread menu bridge. Auto-enable is disabled
            // so contextual enablement comes from the actual App state.
            unsafe {
                submenu.setTitle(&NSString::from_str(spec.label));
                submenu.setAutoenablesItems(false);
                top.setTitle(&NSString::from_str(spec.label));
            }
            for row in spec.rows {
                match row {
                    Row::Separator=>submenu.addItem(&NSMenuItem::separatorItem(mtm)),
                    Row::Item(spec)=>{
                        let action=(spec.command!=Command::Unavailable).then_some(sel!(feCodeWorkbenchMenuAction:));
                        let item=unsafe {NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(),&NSString::from_str(spec.label),action,&NSString::from_str(""))};
                        let tag=items.len() as isize;
                        unsafe {
                            item.setTag(tag);item.setEnabled(false);
                            if action.is_some(){item.setTarget(Some(target.as_super().as_super()));}
                        }
                        submenu.addItem(&item);
                        items.push(NativeItem{spec:*spec,item,enabled:false});
                    }
                }
            }
            top.setSubmenu(Some(&submenu));menubar.addItem(&top);
            tops.push(NativeTop{item:top,#[cfg(feature="gui-smoke")]spec,#[cfg(feature="gui-smoke")]submenu});
        }
        Ok(Self{menubar,target,tops,items})
    }
    fn drain(&self)->Option<(Item,Stamp)>{
        let click=self.target.ivars().queue.try_borrow_mut().ok()?.take()?;
        let item=self.items.get(click.index)?;
        Some((item.spec,click.stamp))
    }
    fn refresh(&mut self,stamp:Stamp){
        for handle in &mut self.items {
            let enabled=stamp.context.enables(handle.spec);
            if enabled!=handle.enabled {
                // SAFETY: retained item, current main thread, only changing
                // its enabled flag. Dispatch checks the retained context
                // stamp again on drain. Key equivalents remain empty: all
                // actual keybindings belong to the app's contextual resolver
                // and must not be bypassed by a native menu interceptor.
                unsafe {handle.item.setEnabled(enabled);}
                handle.enabled=enabled;
            }
        }
        self.target.ivars().displayed.replace(Some(stamp));
    }
    #[cfg(feature="gui-smoke")]
    fn verifies_native_bar(&self)->bool {
        let count=unsafe {self.menubar.numberOfItems()};
        // SAFETY: this fixture inspects only the retained application's
        // currently installed menubar on the main thread, without mutation.
        let titles:Vec<_>=(0..count).filter_map(|index|unsafe {
            self.menubar.itemAtIndex(index).and_then(|item|item.submenu()).map(|menu|menu.title().to_string())
        }).collect();
        let expected:Vec<_>=MENUS.iter().map(|menu|menu.label.to_owned()).collect();
        titles.ends_with(&expected)
    }
    #[cfg(feature="gui-smoke")]
    fn invoke(&self,menu:&str,label:&str)->bool {
        let Some(top)=self.tops.iter().find(|top|top.spec.label==menu)else{return false;};
        let Some(index)=top.spec.rows.iter().position(|row|matches!(row,Row::Item(item) if item.label==label))else{return false;};
        // SAFETY: self-authored disposable native GUI fixture only. Invoke
        // the actual NSMenu callback on a known enabled row, not App::act.
        let Some(item)= (unsafe {top.submenu.itemAtIndex(index as isize)})else{return false;};
        if !unsafe {item.isEnabled()}{return false;}
        unsafe {top.submenu.performActionForItemAtIndex(index as isize);}
        true
    }
}
impl Drop for NativeMenu {
    fn drop(&mut self){
        // SAFETY: MainThreadOnly retained AppKit objects are dropped on the
        // App's main UI thread. Detach our weak action targets first, then
        // remove ONLY our own top-level menu items, preserving Winit's App
        // menu and any unrelated/native menu items.
        unsafe {
            for handle in &self.items {handle.item.setTarget(None);}
            for top in &self.tops {self.menubar.removeItem(&top.item);}
        }
    }
}
#[derive(Default)]
pub(crate) struct State {
    requested:bool,
    attempts:u8,
    native:Option<NativeMenu>,
    clipboard:Option<ClipboardTicket>,
    conflicting_input:bool,
    #[cfg(feature="gui-smoke")]
    smoke:Option<SmokePhase>,
}
#[cfg(feature="gui-smoke")]
#[derive(Clone,Copy)]
enum SmokePhase { VerifyMenu, VerifyNew, VerifySidebar(bool), VerifyGo }
impl State {
    pub(super) fn request(&mut self,smoke:bool){
        self.requested=true;
        #[cfg(feature="gui-smoke")]
        if smoke {self.smoke=Some(SmokePhase::VerifyMenu);}
        #[cfg(not(feature="gui-smoke"))]
        let _=smoke;
    }
    pub(super) fn ensure(&mut self,ctx:&egui::Context)->Result<bool,String>{
        if !self.requested{return Ok(false);}
        if self.native.is_some(){return Ok(true);}
        match NativeMenu::install(ctx){
            Ok(menu)=>{self.native=Some(menu);Ok(true)}
            Err(error)=>{
                self.attempts=self.attempts.saturating_add(1);
                if self.attempts<4 {ctx.request_repaint_after(std::time::Duration::from_millis(50));Ok(false)}
                else{self.requested=false;Err(error)}
            }
        }
    }
    #[cfg(feature="gui-smoke")]
    pub(super) fn smoking(&self)->bool{self.smoke.is_some()}
    #[cfg(feature="gui-smoke")]
    pub(super) fn installed(&self)->bool{self.native.is_some()}
    pub(super) fn take(&self)->Option<(Item,Stamp)>{self.native.as_ref().and_then(NativeMenu::drain)}
    pub(super) fn refresh(&mut self,stamp:Stamp){if let Some(menu)=self.native.as_mut(){menu.refresh(stamp);}}
    pub(super) fn arm_clipboard(&mut self,ticket:ClipboardTicket){self.clipboard=Some(ticket);}
    pub(super) fn take_clipboard(&mut self)->Option<ClipboardTicket>{self.clipboard.take()}
    pub(super) fn outstanding_clipboard(&self)->Option<Clipboard>{self.clipboard.as_ref().map(|ticket|ticket.kind)}
    pub(super) fn record_input(&mut self,conflicting:bool){self.conflicting_input=conflicting;}
    pub(super) fn conflicting_input(&self)->bool{self.conflicting_input}

    #[cfg(feature="gui-smoke")]
    fn activate_smoke(&self,menu:&str,item:&str){assert!(self.native.as_ref().is_some_and(|native|native.invoke(menu,item)),"native menu fixture could not invoke {menu} > {item}");}
}
#[cfg(feature="gui-smoke")]
impl crate::App {
    pub(super) fn drive_menu_smoke(&mut self,c:&egui::Context){
        let Some(phase)=self.native_menu.smoke else{return;};
        match phase {
            SmokePhase::VerifyMenu=>{
                assert!(self.native_menu.native.as_ref().is_some_and(NativeMenu::verifies_native_bar));
                assert!(self.tabs.is_empty(),"fixture must start without user workspace/files");
                self.native_menu.activate_smoke("File","New Text File");self.native_menu.smoke=Some(SmokePhase::VerifyNew);
            }
            SmokePhase::VerifyNew=>{
                assert_eq!(self.tabs.len(),1,"actual AppKit File callback must create one untitled editor");
                let before=self.side;self.native_menu.activate_smoke("View","Toggle Primary Side Bar");self.native_menu.smoke=Some(SmokePhase::VerifySidebar(before));
            }
            SmokePhase::VerifySidebar(before)=>{
                assert_ne!(self.side,before,"actual AppKit View callback must toggle real sidebar");
                self.native_menu.activate_smoke("Go","Go to File…");self.native_menu.smoke=Some(SmokePhase::VerifyGo);
            }
            SmokePhase::VerifyGo=>{
                assert!(self.palette==Some(crate::Overlay::Files),"actual AppKit Go callback must open Quick Open");
                println!("FE_CODE_NATIVE_MENU_SMOKE_PASS: real AppKit File, View and Go callbacks dispatched through the native workbench");
                self.native_menu.smoke=None;self.allow_exit=true;c.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        c.request_repaint_after(std::time::Duration::from_millis(60));
    }
}
