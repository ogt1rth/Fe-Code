//! Native Search view title actions, from searchActionsTopBar.ts. Deliberately
//! omit unsupported Search Editor/Replace providers instead of a dead control.
use super::*;

impl App {
    pub(in crate) fn search_header_actions(&mut self,ui:&mut egui::Ui,hdr:Rect) {
        let has_pattern = !self.search_view.query.is_empty();
        let has_filter = !self.search_paths.include.is_empty() || !self.search_paths.exclude.is_empty();
        let slow=self.search_view.slow_at(Instant::now()) && self.requested.as_ref().is_some_and(|r|Some(r.0)==self.search_view.pending);
        let groups=&self.search_view.groups;
        let folded = !groups.is_empty() && groups.len()==self.search_view.collapsed.len();
        let enabled=self.palette.is_none() && self.pending.is_none();
        for (j,(glyph,label,available)) in [
            (if slow{"search-stop"}else{"refresh"},if slow{"Cancel Search"}else{"Refresh"},slow||has_pattern),
            ("clear-all","Clear Search Results",has_pattern||has_filter||!groups.is_empty()),
            (if folded{"expand-all"}else{"collapse-all"},if folded{"Expand All"}else{"Collapse All"},!groups.is_empty())
        ].into_iter().enumerate() {
            let b=boxat(hdr.right()-105.+24.*j as f32,hdr.center().y-10.,20.,20.);
            let action=chip(ui,b,("search-title",j),glyph,label,false,enabled&&available,16.);
            action.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,enabled&&available,label));
            if action.clicked() {
                match j {
                    0 if slow=>{
                        self.stop_job();
                        self.search_view.resume=false;
                        self.search_view.message="Search canceled.".into();
                        self.status.clone_from(&self.search_view.message);
                    }
                    0=>self.run_search(false),
                    1=>{
                        // Like SearchView.clearSearchResults(true): the first
                        // clear keeps file patterns; a second clear removes them.
                        if !has_pattern {self.search_paths=Default::default();self.search_view.folder=None;}
                        self.stop_job();
                        self.search_view.query.clear();
                        self.search_view.resume=false;
                        self.search_view.clear_results();
                    }
                    _=>{
                        if folded { self.search_view.collapsed.clear(); }
                        else {
                            self.search_view.collapsed=groups.iter().map(|g|g.start).collect();
                            if let Some(navigation::Row::Match(i))=self.search_view.cursor {
                                self.search_view.cursor=groups.iter().find(|g|g.contains(&i)).map(|g|navigation::Row::File(g.start));
                            }
                        }
                        self.search_view.rebuild_rows();
                    }
                }
                return;
            }
        }
    }
}
