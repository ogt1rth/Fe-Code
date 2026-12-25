//! Actual typed Settings layer, native Search field and registered worker.
//! A synthetic deadline checks boundary values without sleeping for the delay.
use super::*;
use fe_settings::SettingValue;
use std::{fs, thread};

fn frame(app:&mut App,c:&egui::Context,events:Vec<egui::Event>){
    let _=c.run(egui::RawInput{
        screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(1080.,710.))),
        events,..Default::default()
    },|c|app.draw(c));
}
fn prefs(a:&mut App,c:&egui::Context,on:bool,ms:u64){
    let mut next=(**a.prefs.user_snapshot()).clone();
    next.set("search.searchOnType",SettingValue::Bool(on)).unwrap();
    next.set("search.searchOnTypeDebouncePeriod",SettingValue::Integer(ms)).unwrap();
    a.prefs.set_user(next);
    frame(a,c,vec![]);frame(a,c,vec![]);
    assert_eq!((a.prefs.values.search_on_type,u64::from(a.prefs.values.search_delay_ms)),(on,ms));
}
fn finish(a:&mut App,c:&egui::Context){
    let until=Instant::now()+Duration::from_secs(4);
    while a.requested.is_some(){a.poll(c);assert!(Instant::now()<until);thread::sleep(Duration::from_millis(2));}
}
fn enter()->egui::Event{egui::Event::Key{key:Key::Enter,physical_key:None,pressed:true,repeat:false,modifiers:egui::Modifiers::NONE}}

#[test]
fn disabled_search_on_type_leaves_real_enter_available_and_zero_period_submits_at_once(){
    let d=tempfile::tempdir().unwrap();fs::write(d.path().join("a.rs"),"needle inside").unwrap();
    let c=egui::Context::default();let mut a=App::new(&c,Some(d.path().to_owned()));
    a.act(Action::Search);prefs(&mut a,&c,false,0);
    frame(&mut a,&c,vec![egui::Event::Text("need".into())]);
    assert!(a.search_view.typing_since().is_none() && a.requested.is_none());
    assert!(a.search_view.message.contains("Enter"));
    frame(&mut a,&c,vec![enter()]);
    assert!(a.requested.is_some());
    finish(&mut a,&c);
    assert_eq!(a.search_view.hits.len(),1);
    prefs(&mut a,&c,true,0);
    c.memory_mut(|m|m.request_focus(egui::Id::new("fe.search.pattern")));
    frame(&mut a,&c,vec![egui::Event::Text("le".into())]);
    assert_eq!(a.search_view.query,"needle");
    assert!(a.search_view.typing_since().is_none() && a.requested.is_some());
    finish(&mut a,&c);
    assert_eq!(a.search_view.hits.len(),1);
}

#[test]
fn resolved_custom_delay_is_used_for_the_actual_job_and_disable_revokes_pending_timer(){
    let d=tempfile::tempdir().unwrap();fs::write(d.path().join("a.rs"),"needle inside").unwrap();
    let c=egui::Context::default();let mut a=App::new(&c,Some(d.path().to_owned()));
    a.act(Action::Search);prefs(&mut a,&c,true,5000);
    frame(&mut a,&c,vec![egui::Event::Text("nee".into())]);
    let t=a.search_view.typing_since().unwrap();
    a.poll_typed_search(&c,t+Duration::from_millis(4999));assert!(a.requested.is_none());
    a.poll_typed_search(&c,t+Duration::from_millis(5000));assert!(a.requested.is_some());
    finish(&mut a,&c);assert_eq!(a.search_view.hits.len(),1);
    frame(&mut a,&c,vec![egui::Event::Text("d".into())]);
    let t=a.search_view.typing_since().unwrap();
    prefs(&mut a,&c,false,5000);
    a.poll_typed_search(&c,t+Duration::from_secs(15));
    assert!(a.requested.is_none() && a.search_view.typing_since().is_none());
    assert!(a.search_view.hits.is_empty());
}
