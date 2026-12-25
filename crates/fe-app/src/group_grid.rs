//! Constrained native split-tree workbench geometry (no editor/model store).
//!
//! Adapted from the pinned Code-OSS 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d
//! `src/vs/base/browser/ui/{grid/gridview.ts,splitview/splitview.ts,sash/sash.ts}`
//! and `src/vs/workbench/browser/parts/editor/editor.ts` (minimum pane size).
//! Copyright (c) Microsoft Corporation. MIT; docs/parity/CODE-OSS-LICENSE.txt.
//! The pinned 4pt sash overlays the shared editor boundary; it is not part
//! of the pane layout. Infeasible minima still compress proportionally to
//! keep tiny native windows bounded.
use eframe::egui::{self, Color32, Id, Pos2, Rect, Sense, Ui, Vec2};
use fe_editor_groups::{Axis, Direction, GroupId, Layout, SplitId, SplitSizing, MAX_GROUPS};

const MIN_PANE: Vec2 = Vec2::new(220., 70.);
const SASH_SIZE: f32 = 4.;
const SASH_HOVER_DELAY: f64 = 0.3;
const MIN_RATIO: u16 = 100;
const MAX_RATIO: u16 = 900;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupPane {
    pub group: GroupId,
    pub rect: Rect,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GridIntent {
    pub activate: Option<GroupId>,
    pub resize: Option<(SplitId, u16)>,
    pub reset: Option<SplitId>,
    pub run_resize: Option<Vec<(SplitId,u16)>>,
    pub sash_interaction: bool,
}

#[derive(Clone, Copy, Debug)]
struct MeasuredSplit {
    id: SplitId,
    first_min: Vec2,
    second_min: Vec2,
}

/// One geometry snapshot of the authoritative `Layout`, never a second tree.
/// At most MAX_GROUPS leaf rectangles and MAX_GROUPS-1 sash rectangles.
pub struct GroupGrid {
    panes: Vec<GroupPane>,
    sashes: Vec<Sash>,
    runs: Vec<AxisRun>,
}

#[derive(Clone,Copy)]
struct RatioNode {
    id:SplitId,
    start:usize,
    middle:usize,
    end:usize,
    old:u16,
}
/// A flat same-axis sibling list measured from the *actual* pane
/// rectangles. Its binary ratios are persisted atomically after a drag.
struct AxisRun {
    dividers:Vec<SplitId>,
    ratios:Vec<RatioNode>,
    sizes:Vec<f32>,
    minima:Vec<f32>,
}
impl AxisRun {
    fn boundary(&self,sash:SplitId)->Option<usize>{self.dividers.iter().position(|id|*id==sash)}
    fn resizable(&self,sash:SplitId)->bool{
        self.boundary(sash).is_some_and(|i|self.sizes[i]+self.sizes[i+1]>self.minima[i]+self.minima[i+1]+0.25)
    }
    fn proposal(&self,sash:Sash,center:f32)->Option<Vec<(SplitId,u16)>>{
        if !center.is_finite(){return None;}
        let i=self.boundary(sash.id)?;
        let lo=self.minima[i]-self.sizes[i];
        let hi=self.sizes[i+1]-self.minima[i+1];
        if lo>hi{return None;}
        let delta=(center-sash.center()).clamp(lo,hi);
        if delta.abs()<0.25{return None;}
        let ratios_for=|d:f32|{
            let mut sizes=self.sizes.clone();
            sizes[i]+=d;sizes[i+1]-=d;
            let mut changes=Vec::new();
            let size=|start:usize,end:usize|sizes[start..end].iter().sum::<f32>();
            for n in &self.ratios{
                let a=size(n.start,n.middle);let b=size(n.middle,n.end);
                if a+b<=0.{return None;}
                let ratio=(a/(a+b)*1000.).round() as u16;
                if !(MIN_RATIO..=MAX_RATIO).contains(&ratio){return None;}
                if ratio!=n.old{changes.push((n.id,ratio));}
            }
            Some(changes)
        };
        if let Some(changes)=ratios_for(delta){return (!changes.is_empty()).then_some(changes);}
        // Respect the legacy portable per-mille range without jumping to
        // a different divider or resizing an unrelated sibling. Find the
        // farthest representable position along the user's requested drag.
        let _=ratios_for(0.)?;
        let (mut low,mut high)=(0.,1.);
        for _ in 0..14{
            let mid=(low+high)*0.5;
            if ratios_for(delta*mid).is_some(){low=mid;}else{high=mid;}
        }
        let changes=ratios_for(delta*low)?;
        (!changes.is_empty()).then_some(changes)
    }
}

#[derive(Clone, Copy, Debug)]
struct Sash {
    id: SplitId,
    axis: Axis,
    rect: Rect,
    begin: f32,
    available: f32,
    first: f32,
    min: f32,
    max: f32,
    ratio: u16,
}

impl Sash {
    fn center(self) -> f32 {
        self.begin+self.first
    }
    fn enabled(self) -> bool {
        self.rect.is_positive() && self.available > 0. && self.max > self.min
    }
    fn ratio_for_center(self, center: f32) -> Option<u16> {
        if !self.enabled() || !center.is_finite() {
            return None;
        }
        let desired = (center-self.begin).clamp(self.min,self.max);
        // Releasing or pressing an already constrained sash must not change
        // its persisted proportional size, nor repeatedly round idle frames.
        if (desired - self.first).abs() < 0.25 {
            return None;
        }
        let ratio = ((desired / self.available * 1000.).round() as u16).clamp(MIN_RATIO, MAX_RATIO);
        (ratio != self.ratio).then_some(ratio)
    }
    fn widget_id(self, ui: &Ui) -> Id {
        ui.id().with(("editor-grid-sash", self.id.get()))
    }
}

#[derive(Clone, Copy)]
struct Anchor {
    split: SplitId,
    widget: Id,
    offset: f32,
}
#[derive(Clone,Copy)]
struct HoverAnchor { split:SplitId, since:f64 }

fn axis_size(size: Vec2, axis: Axis) -> f32 {
    match axis {
        Axis::Horizontal => size.x,
        Axis::Vertical => size.y,
    }
}
fn axis_pos(pos: Pos2, axis: Axis) -> f32 {
    match axis {
        Axis::Horizontal => pos.x,
        Axis::Vertical => pos.y,
    }
}
fn with_axis(mut p: Pos2, axis: Axis, value: f32) -> Pos2 {
    match axis {
        Axis::Horizontal => p.x = value,
        Axis::Vertical => p.y = value,
    }
    p
}

fn measure(
    tree: &Layout,
    leaves: &mut Vec<GroupId>,
    splits: &mut Vec<MeasuredSplit>,
    depth: usize,
) -> Option<Vec2> {
    // A full binary tree of 16 leaves has at most 15 split nodes on a path.
    // Validate before recursive geometry traversal even though EditorGroups
    // itself also enforces the capacity and never duplicates group/split IDs.
    if depth >= MAX_GROUPS {
        return None;
    }
    match tree {
        Layout::Group(group) => {
            if leaves.len() == MAX_GROUPS || leaves.contains(group) {
                return None;
            }
            leaves.push(*group);
            Some(MIN_PANE)
        }
        Layout::Split {
            id,
            axis,
            first_per_mille,
            first,
            second,
        } => {
            if splits.len() == MAX_GROUPS - 1
                || splits.iter().any(|s| s.id == *id)
                || !(MIN_RATIO..=MAX_RATIO).contains(first_per_mille)
            {
                return None;
            }
            // Reserve the bounded slot before visiting descendants.
            let index = splits.len();
            splits.push(MeasuredSplit {
                id: *id,
                first_min: Vec2::ZERO,
                second_min: Vec2::ZERO,
            });
            let a = measure(first, leaves, splits, depth + 1)?;
            let b = measure(second, leaves, splits, depth + 1)?;
            splits[index].first_min = a;
            splits[index].second_min = b;
            Some(match axis {
                Axis::Horizontal => Vec2::new(a.x+b.x,a.y.max(b.y)),
                Axis::Vertical => Vec2::new(a.x.max(b.x),a.y+b.y),
            })
        }
    }
}

/// Child minima aggregate across the split axis. Like SplitView.resize, clamp
/// both children simultaneously; unlike its scrollable canvas, a window too
/// small for all minima is proportionally compressed and has no movable sash
/// along that infeasible split until its client size recovers.
fn interval(available: f32, first_min: f32, second_min: f32) -> (f32, f32) {
    if first_min + second_min > available {
        let pos = available * (first_min / (first_min + second_min));
        return (pos, pos);
    }
    let natural_min = first_min.min(available);
    let natural_max = (available - second_min).max(natural_min);
    let lo = natural_min.max(available * (f32::from(MIN_RATIO) / 1000.));
    let hi = natural_max.min(available * (f32::from(MAX_RATIO) / 1000.));
    if lo <= hi {
        (lo, hi)
    } else {
        // A deep subtree may require >90% or <10%. Respect its feasible min
        // size instead of promising a persistable ratio outside the model ABI.
        let fixed = if natural_min > hi {
            natural_min
        } else {
            natural_max
        };
        (fixed, fixed)
    }
}

impl GroupGrid {
    /// Return None for invalid/unbounded source trees or invalid coordinates.
    /// Finite empty rectangles are valid and never produce negative children.
    pub fn layout(layout: &Layout, client: Rect) -> Option<Self> {
        if !client.min.x.is_finite()
            || !client.min.y.is_finite()
            || !client.max.x.is_finite()
            || !client.max.y.is_finite()
            || !client.width().is_finite()
            || !client.height().is_finite()
            || client.is_negative()
        {
            return None;
        }
        let mut groups = Vec::with_capacity(MAX_GROUPS);
        let mut measured = Vec::with_capacity(MAX_GROUPS - 1);
        measure(layout, &mut groups, &mut measured, 0)?;
        let mut grid = Self {
            panes: Vec::with_capacity(groups.len()),
            sashes: Vec::with_capacity(measured.len()),
            runs: Vec::new(),
        };
        grid.place(layout, client, &measured)?;
        grid.measure_runs(layout,None,&measured);
        Some(grid)
    }

    pub fn panes(&self) -> &[GroupPane] {
        &self.panes
    }
    pub fn sash_hit_rects(&self)->Vec<Rect>{
        self.sashes.iter().copied().filter(|s|self.sash_enabled(*s)).map(|s|s.rect).collect()
    }
    fn measure_runs(&mut self,node:&Layout,parent:Option<Axis>,measured:&[MeasuredSplit]){
        let Layout::Split{axis,first,second,..}=node else{return;};
        if parent!=Some(*axis){
            let items=node.axis_items(*axis);
            if items.len()>2{
                let mut sizes=vec![];let mut minima=vec![];
                for item in items{
                    let groups=item.groups();
                    let mut begin=f32::INFINITY;let mut end=f32::NEG_INFINITY;
                    for pane in &self.panes{
                        if groups.contains(&pane.group){
                            begin=begin.min(axis_pos(pane.rect.min,*axis));
                            end=end.max(axis_pos(pane.rect.max,*axis));
                        }
                    }
                    sizes.push((end-begin).max(0.));
                    let min=match item{
                        Layout::Group(_)=>MIN_PANE,
                        Layout::Split{id,axis,..}=>{
                            let m=measured.iter().find(|m|m.id==*id).expect("measured subtree");
                            match axis{
                                Axis::Horizontal=>Vec2::new(m.first_min.x+m.second_min.x,m.first_min.y.max(m.second_min.y)),
                                Axis::Vertical=>Vec2::new(m.first_min.x.max(m.second_min.x),m.first_min.y+m.second_min.y),
                            }
                        }
                    };
                    minima.push(axis_size(min,*axis));
                }
                fn nodes(node:&Layout,axis:Axis,next:&mut usize,dividers:&mut Vec<SplitId>,ratios:&mut Vec<RatioNode>){
                    match node{
                        Layout::Split{id,axis:own,first_per_mille,first,second}if *own==axis=>{
                            let start=*next;
                            nodes(first,axis,next,dividers,ratios);let middle=*next;
                            dividers.push(*id);
                            nodes(second,axis,next,dividers,ratios);
                            ratios.push(RatioNode{id:*id,start,middle,end:*next,old:*first_per_mille});
                        }
                        _=>*next+=1,
                    }
                }
                let mut dividers=vec![];let mut ratios=vec![];let mut next=0;
                nodes(node,*axis,&mut next,&mut dividers,&mut ratios);
                self.runs.push(AxisRun{dividers,ratios,sizes,minima});
            }
        }
        self.measure_runs(first,Some(*axis),measured);
        self.measure_runs(second,Some(*axis),measured);
    }
    fn run_for(&self,sash:SplitId)->Option<&AxisRun>{
        self.runs.iter().find(|run|run.boundary(sash).is_some())
    }
    fn sash_enabled(&self,sash:Sash)->bool{
        if let Some(run)=self.run_for(sash.id){sash.rect.is_positive()&&run.resizable(sash.id)}
        else{sash.enabled()}
    }
    /// Code-OSS SplitView's default Auto sizing uses actual existing
    /// sibling sizes (difference <=2 logical pixels means distribute).
    /// Orthogonal subtrees are single sized items, never flattened across
    /// the perpendicular editor arrangement.
    pub fn auto_sizing(&self,layout:&Layout,group:GroupId,direction:Direction)->SplitSizing{
        let axis=direction.axis();
        let Some(run)=layout.axis_run_for_group(group,axis)else{return SplitSizing::Split;};
        let items=run.axis_items(axis);
        let mut min=f32::INFINITY;let mut max=f32::NEG_INFINITY;
        for item in items {
            let groups=item.groups();
            let mut begin=f32::INFINITY;let mut end=f32::NEG_INFINITY;
            for pane in &self.panes {
                if groups.contains(&pane.group) {
                    begin=begin.min(axis_pos(pane.rect.min,axis));
                    end=end.max(axis_pos(pane.rect.max,axis));
                }
            }
            let size=end-begin;
            if !size.is_finite(){return SplitSizing::Split;}
            min=min.min(size);max=max.max(size);
        }
        if max-min<=2. {SplitSizing::Distribute}else{SplitSizing::Split}
    }

    fn place(&mut self, tree: &Layout, rect: Rect, measured: &[MeasuredSplit]) -> Option<()> {
        match tree {
            Layout::Group(group) => self.panes.push(GroupPane {
                group: *group,
                rect,
            }),
            Layout::Split {
                id,
                axis,
                first_per_mille,
                first,
                second,
            } => {
                let m = measured.iter().find(|m| m.id == *id)?;
                let total = axis_size(rect.size(), *axis);
                let available = total;
                let (min, max) = interval(
                    available,
                    axis_size(m.first_min, *axis),
                    axis_size(m.second_min, *axis),
                );
                let first_size =
                    (available * (f32::from(*first_per_mille) / 1000.)).clamp(min, max);
                let begin = axis_pos(rect.min, *axis);
                let end = axis_pos(rect.max, *axis);
                // Clamp after addition too: subpixel rounding must not place
                // either child beyond its parent, even with a zero-size client.
                let a_end = (begin + first_size).clamp(begin, end);
                let a_max = with_axis(rect.max, *axis, a_end);
                let b_min = with_axis(rect.min, *axis, a_end);
                self.sashes.push(Sash {
                    id: *id,
                    axis: *axis,
                    rect: Rect::from_min_max(
                        with_axis(rect.min,*axis,(a_end-SASH_SIZE*0.5).max(begin)),
                        with_axis(rect.max,*axis,(a_end+SASH_SIZE*0.5).min(end)),
                    ),
                    begin,
                    available,
                    first: first_size,
                    min,
                    max,
                    ratio: *first_per_mille,
                });
                self.place(first, Rect::from_min_max(rect.min, a_max), measured)?;
                self.place(second, Rect::from_min_max(b_min, rect.max), measured)?;
            }
        }
        Some(())
    }

    /// Call once on the parent UI *before* painting group contents. The
    /// caller sets `interactive=false` for modal/blocked/disallowed input,
    /// decides focus ownership, and commits any returned resize through the
    /// real EditorGroups::resize_split. No event is removed from egui input.
    ///
    /// Only a primary press physically inside the 4pt overlay sash captures drag.
    /// Idle sashes are hover-only because egui's expanded hit-test radius
    /// would otherwise steal drags beginning just inside adjacent editors.
    /// Once captured, the split's stable ID owns drag until release; use the
    /// pointer's absolute position minus its original offset (not cumulative
    /// frame deltas, which drift when layout changes or rounding is applied).
    pub fn interact(
        &self,
        ui: &Ui,
        active: GroupId,
        interactive: bool,
    ) -> GridIntent {
        let mut intent = GridIntent::default();
        let ctx = ui.ctx();
        let interactive = interactive && ui.is_enabled();
        let slot = ui.id().with("editor-grid-drag-anchor");
        let mut anchor = ctx.data(|data| data.get_temp::<Anchor>(slot));
        let (pressed, down, released, clicked, double_clicked, press_pos, current, other_button) = ui.input(|i| {
            let p = &i.pointer;
            let press = p.press_origin().or_else(|| {
                i.events.iter().rev().find_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    } => Some(*pos),
                    _ => None,
                })
            });
            (
                p.primary_pressed(),
                p.primary_down(),
                p.button_released(egui::PointerButton::Primary),
                p.button_clicked(egui::PointerButton::Primary),
                p.button_double_clicked(egui::PointerButton::Primary),
                press,
                p.interact_pos(),
                p.button_down(egui::PointerButton::Secondary)
                    || p.button_down(egui::PointerButton::Middle),
            )
        });
        // Do not transfer a stale capture to a new split/model, or process
        // input while a modal layer has been established by the caller.
        if anchor.is_some_and(|a| {
            !interactive
                || (!down && !released)
                || !self
                    .sashes
                    .iter()
                    .any(|s| s.id == a.split && self.sash_enabled(*s) && s.widget_id(ui) == a.widget)
                || (down && ctx.dragging_something_else(a.widget))
        }) {
            if let Some(a) = anchor.take() {
                if ctx.is_being_dragged(a.widget) {
                    ctx.stop_dragging();
                }
            }
            ctx.data_mut(|d| d.remove::<Anchor>(slot));
        }
        let exact_press = press_pos
            .filter(|&p| ui.clip_rect().contains(p) && ctx.layer_id_at(p) == Some(ui.layer_id()));
        if interactive && pressed && !other_button && anchor.is_none() {
            if let Some(p) = exact_press {
                if let Some(sash) = self.sashes.iter().copied().find(|s| self.sash_enabled(*s)&&contains(s.rect,p)) {
                    intent.sash_interaction=true;
                    if down {
                        let widget = sash.widget_id(ui);
                        let a = Anchor {
                            split: sash.id,
                            widget,
                            offset: axis_pos(p, sash.axis) - sash.center(),
                        };
                        // No ordinary click/drag response is requested for any
                        // adjacent pane. The exact overlay sash gets capture.
                        ctx.set_dragged_id(widget);
                        ctx.data_mut(|d| d.insert_temp(slot, a));
                        anchor = Some(a);
                    } else if released && clicked && Self::reset_click(ui,sash.id,double_clicked) {
                        // A fast click can press and release in one native
                        // frame. Preserve the exact double-click reset even
                        // when no drag anchor needs to be retained.
                        intent.reset=Some(sash.id);
                    }
                } else if let Some(pane) = self.panes.iter().find(|pane| contains(pane.rect, p)) {
                    if pane.group != active {
                        intent.activate = Some(pane.group);
                    }
                }
            }
        }
        intent.sash_interaction|=anchor.is_some();
        let hovered=self.sashes.iter().copied().find(|s|interactive&&anchor.is_none()
            &&self.sash_enabled(*s)&&ui.rect_contains_pointer(s.rect)&&!ctx.dragging_something_else(s.widget_id(ui))).map(|s|s.id);
        let hover_slot=ui.id().with("editor-grid-sash-hover");
        let now=ui.input(|i|i.time);
        if let Some(hovered)=hovered {
            let state=ctx.data(|d|d.get_temp::<HoverAnchor>(hover_slot));
            let since=state.filter(|s|s.split==hovered).map_or(now,|s|s.since);
            ctx.data_mut(|d|d.insert_temp(hover_slot,HoverAnchor{split:hovered,since}));
            if now-since<SASH_HOVER_DELAY{ctx.request_repaint_after(std::time::Duration::from_secs_f64(SASH_HOVER_DELAY-(now-since).max(0.)));}
        }else{ctx.data_mut(|d|d.remove::<HoverAnchor>(hover_slot));}
        for sash in self.sashes.iter().copied() {
            if !sash.rect.is_positive() {
                continue;
            }
            let widget = sash.widget_id(ui);
            let owned = anchor.is_some_and(|a| a.widget == widget);
            // Register precisely the overlay hit area; no focusable widget and
            // no click interception. The active drag is on egui's same ID.
            let _ = ui.interact(
                sash.rect,
                widget,
                Sense {
                    click: false,
                    drag: interactive && owned && down && !released,
                    focusable: false,
                },
            );
            if interactive && (owned || hovered==Some(sash.id)) {
                ctx.set_cursor_icon(match sash.axis {
                    Axis::Horizontal => egui::CursorIcon::ResizeHorizontal,
                    Axis::Vertical => egui::CursorIcon::ResizeVertical,
                });
            }
            if owned && interactive && (down || released) {
                if let (Some(a), Some(p)) = (anchor, current) {
                    let center=axis_pos(p,sash.axis)-a.offset;
                    if let Some(run)=self.run_for(sash.id){
                        intent.run_resize=run.proposal(sash,center);
                    }else{
                        intent.resize=sash.ratio_for_center(center).map(|ratio|(sash.id,ratio));
                    }
                }
            }
            // Native double click on the *same exact sash*, without
            // transferring a stale click across a neighboring split.
            if owned && interactive && released && clicked
                && current.is_some_and(|p|contains(sash.rect,p))
                && Self::reset_click(ui,sash.id,double_clicked) {
                intent.reset=Some(sash.id);
                intent.resize=None;
                intent.run_resize=None;
            }
        }
        if intent.resize.is_some() || intent.reset.is_some() || intent.run_resize.is_some() {
            ctx.request_repaint();
        }
        if released {
            if let Some(a) = anchor {
                if ctx.is_being_dragged(a.widget) {
                    ctx.stop_dragging();
                }
                ctx.data_mut(|d| d.remove::<Anchor>(slot));
            }
        }
        intent
    }
    fn reset_click(ui:&Ui,split:SplitId,double_clicked:bool)->bool {
        let slot=ui.id().with("editor-grid-sash-reset-click");
        let ctx=ui.ctx();
        let previous=ctx.data(|d|d.get_temp::<SplitId>(slot));
        if double_clicked&&previous==Some(split){
            ctx.data_mut(|d|d.remove::<SplitId>(slot));true
        }else{ctx.data_mut(|d|d.insert_temp(slot,split));false}
    }
    /// Paint *after* both adjoining panes so the 4pt active stripe and
    /// idle 1pt border occupy the same shared boundary, never a dead gutter.
    /// The source delays hover paint by 300ms but gives a captured drag
    /// immediate feedback.
    pub fn paint_sashes(&self,ui:&Ui,interactive:bool,border:Color32,accent:Color32){
        let ctx=ui.ctx();
        let active=ctx.data(|d|d.get_temp::<Anchor>(ui.id().with("editor-grid-drag-anchor")));
        let hover=ctx.data(|d|d.get_temp::<HoverAnchor>(ui.id().with("editor-grid-sash-hover")));
        let now=ui.input(|i|i.time);
        for sash in self.sashes.iter().copied(){
            if !sash.rect.is_positive(){continue;}
            if interactive && (active.is_some_and(|a|a.split==sash.id)
                || hover.is_some_and(|h|h.split==sash.id&&now-h.since>=SASH_HOVER_DELAY))
            {
                ui.painter().rect_filled(sash.rect,0.,accent);
            }else{
                let center=sash.center();
                // splitview.css draws the 1px separator pseudo-element at
                // the start of the following view, not a centered stroke.
                let line=match sash.axis{
                    Axis::Horizontal=>Rect::from_min_max(Pos2::new(center,sash.rect.min.y),
                        Pos2::new((center+1.).min(sash.rect.max.x),sash.rect.max.y)),
                    Axis::Vertical=>Rect::from_min_max(Pos2::new(sash.rect.min.x,center),
                        Pos2::new(sash.rect.max.x,(center+1.).min(sash.rect.max.y))),
                };
                if line.is_positive(){ui.painter().rect_filled(line,0.,border);}
            }
        }
    }
}

// Half-open pane rectangles assign boundary pixels exactly once. Overlay
// sashes take pointer precedence only within their exact enabled hit area.
fn contains(rect: Rect, p: Pos2) -> bool {
    p.x >= rect.min.x && p.x < rect.max.x && p.y >= rect.min.y && p.y < rect.max.y
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Context, Event, Modifiers, PointerButton, RawInput};
    use fe_editor_groups::{Direction, EditorGroups, SplitMode};

    fn split(groups: &mut EditorGroups, at: GroupId, direction: Direction) -> (GroupId, SplitId) {
        let result = groups.split(at, direction, SplitMode::Empty).unwrap();
        (result.group, result.split)
    }
    fn rect(w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(20., 20.), vec2(w, h))
    }
    fn no_overlap(a: Rect, b: Rect) -> bool {
        !a.intersect(b).is_positive()
    }
    fn check_geometry(grid: &GroupGrid, client: Rect) {
        let rects: Vec<_> = grid
            .panes()
            .iter()
            .map(|p| p.rect)
            .collect();
        for (i, r) in rects.iter().enumerate() {
            assert!(!r.is_negative());
            assert!(client.contains_rect(*r));
            assert!(rects[i + 1..].iter().all(|other| no_overlap(*r, *other)));
        }
        let area: f32 = rects.iter().map(|r| r.width() * r.height()).sum();
        assert!((area - client.width() * client.height()).abs() < (area * 1e-6).max(0.5));
        for sash in &grid.sashes {
            assert!(!sash.rect.is_negative()&&client.contains_rect(sash.rect));
            assert!(axis_size(sash.rect.size(),sash.axis)<=SASH_SIZE+0.001);
        }
    }

    #[test]
    fn single_leaf_exact_visible_client() {
        let groups = EditorGroups::new();
        let client = rect(800., 500.);
        let grid = GroupGrid::layout(groups.layout(), client).unwrap();
        assert_eq!(
            grid.panes(),
            &[GroupPane {
                group: groups.active_group(),
                rect: client
            }]
        );
        assert!(grid.sashes.is_empty());
        check_geometry(&grid, client);
    }
    #[test]
    fn measured_auto_sizing_and_same_axis_adjacent_ratios_are_exact() {
        let mut groups=EditorGroups::new();let a=groups.active_group();
        let b=groups.split(a,Direction::Right,SplitMode::Empty).unwrap();
        let client=rect(1800.,600.);
        let grid=GroupGrid::layout(groups.layout(),client).unwrap();
        assert_eq!(grid.auto_sizing(groups.layout(),b.group,Direction::Right),SplitSizing::Distribute);
        let c=groups.split_with_sizing(b.group,Direction::Right,SplitMode::Empty,SplitSizing::Distribute).unwrap();
        let grid=GroupGrid::layout(groups.layout(),client).unwrap();
        let before:Vec<_>=grid.panes().iter().map(|p|p.rect.width()).collect();
        assert!(before.iter().all(|w|(*w-before[0]).abs()<=2.));
        let boundary=grid.sashes.iter().find(|s|s.id==b.split).copied().unwrap();
        let changes=grid.run_for(b.split).unwrap().proposal(boundary,boundary.center()+120.).unwrap();
        groups.resize_splits(&changes).unwrap();
        let after=GroupGrid::layout(groups.layout(),client).unwrap();
        let sizes:Vec<_>=after.panes().iter().map(|p|p.rect.width()).collect();
        assert!((sizes[0]-before[0]-120.).abs()<2. && (sizes[1]-before[1]+120.).abs()<2.);
        assert!((sizes[2]-before[2]).abs()<2.,"unrelated sibling must retain size");
        assert_eq!(after.auto_sizing(groups.layout(),c.group,Direction::Right),SplitSizing::Split);
        groups.distribute_split_run(c.split).unwrap();
        let reset=GroupGrid::layout(groups.layout(),client).unwrap();
        assert_eq!(reset.auto_sizing(groups.layout(),a,Direction::Right),SplitSizing::Distribute);
    }

    #[test]
    fn mixed_axis_tree_uses_real_order_ratios_and_minima() {
        let mut groups = EditorGroups::new();
        let a = groups.active_group();
        let (b, ab) = split(&mut groups, a, Direction::Right);
        let (c, bc) = split(&mut groups, b, Direction::Down);
        let (d, _) = split(&mut groups, b, Direction::Left);
        groups.resize_split(ab, 800).unwrap();
        groups.resize_split(bc, 100).unwrap();
        let client = rect(900., 320.);
        let grid = GroupGrid::layout(groups.layout(), client).unwrap();
        assert_eq!(
            grid.panes().iter().map(|p| p.group).collect::<Vec<_>>(),
            vec![a, d, b, c]
        );
        assert!(grid
            .panes
            .iter()
            .all(|p| p.rect.width() >= 220. && p.rect.height() >= 70.));
        // Root preferred 80%, but the right subtree contains two columns.
        assert_eq!(grid.panes[0].rect.width(),460.);
        assert_eq!(grid.panes[1].rect.height(), 70.);
        check_geometry(&grid, client);
    }

    #[test]
    fn capacity_tiny_clients_and_malformed_tree() {
        let mut groups = EditorGroups::new();
        let a = groups.active_group();
        for i in 1..MAX_GROUPS {
            let _ = split(
                &mut groups,
                a,
                if i % 2 == 0 {
                    Direction::Right
                } else {
                    Direction::Down
                },
            );
        }
        for (w, h) in [(0., 0.), (1., 1.), (0., 500.), (120., 17.), (6000., 1400.)] {
            let client = rect(w, h);
            let grid = GroupGrid::layout(groups.layout(), client).unwrap();
            assert_eq!(grid.panes().len(), MAX_GROUPS);
            assert_eq!(grid.sashes.len(), MAX_GROUPS - 1);
            check_geometry(&grid, client);
        }
        assert!(GroupGrid::layout(groups.layout(), Rect::NOTHING).is_none());
        let Layout::Split { id, .. } = groups.layout() else {
            unreachable!()
        };
        let bad = Layout::Split {
            id: *id,
            axis: Axis::Horizontal,
            first_per_mille: 500,
            first: Box::new(Layout::Group(a)),
            second: Box::new(Layout::Group(a)),
        };
        assert!(GroupGrid::layout(&bad, rect(100., 100.)).is_none());
    }

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }
    fn frame(
        ctx: &Context,
        groups: &EditorGroups,
        events: Vec<Event>,
        interactive: bool,
    ) -> (GridIntent, egui::CursorIcon, bool) {
        let mut intent = GridIntent::default();
        let mut near_clicked = false;
        let client = rect(900., 500.);
        let output = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 600.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let grid = GroupGrid::layout(groups.layout(), client).unwrap();
                    let event_count = ui.input(|i| i.events.len());
                    intent = grid.interact(
                        ui,
                        groups.active_group(),
                        interactive,
                    );
                    assert_eq!(
                        ui.input(|i| i.events.len()),
                        event_count,
                        "grid must not consume raw events"
                    );
                    // Actual ordinary egui widget immediately inside the second
                    // pane verifies that grid selection doesn't intercept clicks.
                    let b = grid.panes()[1].rect;
                    let near = Rect::from_min_size(b.min + vec2(1., 15.), vec2(65., 35.));
                    let response =
                        ui.interact(near, ui.id().with("near-pane-action"), Sense::click());
                    near_clicked = response.clicked();
                    grid.paint_sashes(ui,interactive,Color32::GRAY,Color32::BLUE);
                });
            },
        );
        (intent, output.platform_output.cursor_icon, near_clicked)
    }

    #[test]
    fn actual_egui_primary_drag_tracks_stable_id_and_absolute_position() {
        let mut groups = EditorGroups::new();
        let a = groups.active_group();
        let (_, id) = split(&mut groups, a, Direction::Right);
        let client = rect(900., 500.);
        let grid = GroupGrid::layout(groups.layout(), client).unwrap();
        let p = grid.sashes[0].rect.center() + vec2(1., 0.);
        let ctx = Context::default();
        frame(&ctx, &groups, vec![], true);
        let (start, cursor, _) = frame(
            &ctx,
            &groups,
            vec![Event::PointerMoved(p), button(p, true)],
            true,
        );
        assert_eq!(start,GridIntent{sash_interaction:true,..Default::default()});
        assert_eq!(cursor, egui::CursorIcon::ResizeHorizontal);
        let drag_id = ctx.dragged_id().expect("real egui drag capture");
        let moved = p + vec2(100., 0.);
        let (update, _, _) = frame(&ctx, &groups, vec![Event::PointerMoved(moved)], true);
        assert_eq!(ctx.dragged_id(), Some(drag_id));
        assert_eq!(update.activate, None);
        let (which, ratio) = update.resize.unwrap();
        assert_eq!(which, id);
        assert_eq!(ratio,611); // 500 + 100/900 in permille; sash is overlay
        groups.resize_split(which, ratio).unwrap();
        let further = p + vec2(140., 0.);
        let (update, _, _) = frame(&ctx, &groups, vec![Event::PointerMoved(further)], true);
        assert_eq!(update.resize, Some((id, 656)));
        groups.resize_split(id, 656).unwrap();
        let (update, _, _) = frame(&ctx, &groups, vec![button(further, false)], true);
        // Quantized ratio may differ by < 1pt; must not move a whole step.
        assert_eq!(update.activate, None);
        assert!(update.resize.is_none());
        assert_eq!(ctx.dragged_id(), None);
    }

    #[test]
    fn pane_press_routes_without_intercepting_near_widget_or_secondary_click() {
        let mut groups = EditorGroups::new();
        let a = groups.active_group();
        let (b, _) = split(&mut groups, a, Direction::Right);
        groups.activate_group(a).unwrap();
        let client = rect(900., 500.);
        let grid = GroupGrid::layout(groups.layout(), client).unwrap();
        // 2pt beside the sash, inside the real neighboring action's area.
        let p = grid.panes[1].rect.min + vec2(2., 25.);
        let ctx = Context::default();
        frame(&ctx, &groups, vec![], true);
        let (intent, _, _) = frame(
            &ctx,
            &groups,
            vec![Event::PointerMoved(p), button(p, true)],
            true,
        );
        assert_eq!(intent.activate, Some(b));
        assert!(intent.resize.is_none());
        assert!(ctx.dragged_id().is_none());
        groups.activate_group(b).unwrap();
        let (intent, _, clicked) = frame(&ctx, &groups, vec![button(p, false)], true);
        assert_eq!(intent, GridIntent::default());
        assert!(clicked);
        let left = grid.panes[0].rect.center();
        let (intent, _, _) = frame(
            &ctx,
            &groups,
            vec![
                Event::PointerMoved(left),
                Event::PointerButton {
                    pos: left,
                    button: PointerButton::Secondary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
            true,
        );
        assert_eq!(intent, GridIntent::default());
        let ctx = Context::default();
        frame(&ctx, &groups, vec![], false);
        let (intent, _, _) = frame(
            &ctx,
            &groups,
            vec![Event::PointerMoved(left), button(left, true)],
            false,
        );
        assert_eq!(intent, GridIntent::default());
    }
    #[test]
    fn source_overlay_sash_geometry_hover_delay_and_exact_pointer_precedence() {
        let mut groups=EditorGroups::new();let a=groups.active_group();
        let (b,_)=split(&mut groups,a,Direction::Right);
        groups.activate_group(a).unwrap();
        let client=rect(900.,500.);
        let grid=GroupGrid::layout(groups.layout(),client).unwrap();
        assert_eq!(grid.panes[0].rect.right(),grid.panes[1].rect.left());
        assert_eq!(grid.panes[0].rect.width(),450.);
        assert_eq!(grid.sashes[0].rect.width(),4.);
        let p=grid.panes[1].rect.min+vec2(1.,25.);
        assert!(grid.sashes[0].rect.contains(p));
        let ctx=Context::default();
        let draw=|time,events|ctx.run(RawInput{
            screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(1000.,600.))),events,time:Some(time),..Default::default()
        },|ctx|egui::CentralPanel::default().show(ctx,|ui|{
            let _=grid.interact(ui,a,true);
            grid.paint_sashes(ui,true,Color32::GRAY,Color32::BLUE);
        }).inner);
        let _=draw(0.,vec![]);
        let first=draw(0.05,vec![Event::PointerMoved(p)]);
        let line=Rect::from_min_size(Pos2::new(grid.panes[1].rect.left(),client.top()),vec2(1.,client.height()));
        assert!(first.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.fill==Color32::GRAY&&r.rect==line)));
        let marker=|out:egui::FullOutput|out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.fill==Color32::BLUE&&r.rect==grid.sashes[0].rect));
        assert!(!marker(first),"source hover delayed, not permanently painted");
        assert!(!marker(draw(0.2,vec![])));
        assert!(marker(draw(0.4,vec![])),"source 4px hover overlay");
        let (press,_,_)=frame(&ctx,&groups,vec![Event::PointerMoved(p),button(p,true)],true);
        assert!(press.sash_interaction);
        assert_eq!(press.activate,None);
        assert!(ctx.dragged_id().is_some());
        let (release,_,clicked)=frame(&ctx,&groups,vec![button(p,false)],true);
        assert!(release.sash_interaction);
        assert!(!clicked,"sash must not activate the neighboring editor action");
        assert_eq!(groups.active_group(),a);
        assert_ne!(a,b);
    }
}
