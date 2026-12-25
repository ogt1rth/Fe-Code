//! Adapted contract tests from Code-OSS
//! src/vs/workbench/test/browser/parts/editor/editorGroupModel.test.ts
//! (Copyright (c) Microsoft Corporation, MIT; docs/parity/CODE-OSS-LICENSE.txt).
//! Synthetic text/dirty metadata only; no files opened or written.
use fe_editor_groups::*;
use std::{collections::BTreeMap, path::Path};

fn active() -> OpenOptions {
    OpenOptions::default()
}
fn at(index: usize) -> OpenOptions {
    OpenOptions {
        index: Some(index),
        ..active()
    }
}
fn inactive() -> OpenOptions {
    OpenOptions {
        index: None,
        activate: false,
    }
}
fn clean(_: WorkingCopyId) -> Option<WorkingCopyState> {
    Some(WorkingCopyState {
        dirty: false,
        epoch: 0,
    })
}
fn dirty(_: WorkingCopyId) -> Option<WorkingCopyState> {
    Some(WorkingCopyState {
        dirty: true,
        epoch: 5,
    })
}
fn ordered(m: &EditorGroups, g: GroupId) -> Vec<TabId> {
    m.group(g).unwrap().tabs().iter().map(|t| t.id).collect()
}
fn required(error: Error) -> Vec<DiscardApproval> {
    match error {
        Error::NeedsDiscard(r) => r,
        other => panic!("Expected dirty close veto, got {other:?}"),
    }
}

#[test]
fn inactive_open_insertion_and_mru() {
    // Adapted from Multiple Editors - Pinned and Not Active.
    let mut m = EditorGroups::new();
    let g = m.active_group();
    let a = m.new_untitled(g, inactive()).unwrap().tab;
    let b = m.new_untitled(g, inactive()).unwrap().tab;
    let c = m.new_untitled(g, inactive()).unwrap().tab;
    assert_eq!(ordered(&m, g), [a, c, b]);
    assert_eq!(m.group(g).unwrap().mru(), [a, c, b]);
    assert_eq!(m.group(g).unwrap().active(), Some(a));
    m.activate_tab(b).unwrap();
    assert_eq!(m.group(g).unwrap().mru(), [b, a, c]);
    assert!(m.validate());
}

#[test]
fn closing_picks_next_from_mru() {
    // Adapted from Multiple Editors - closing picks next from MRU list.
    let mut m = EditorGroups::new();
    let g = m.active_group();
    let tabs: Vec<_> = (0..5)
        .map(|_| m.new_untitled(g, active()).unwrap().tab)
        .collect();
    let [a, b, c, d, e] = tabs.as_slice() else {
        panic!()
    };
    assert_eq!(m.group(g).unwrap().active(), Some(*e));
    m.close_tab(*e, &[], clean).unwrap();
    assert_eq!(m.group(g).unwrap().active(), Some(*d));
    m.activate_tab(*a).unwrap();
    m.activate_tab(*d).unwrap();
    m.close_tab(*d, &[], clean).unwrap();
    assert_eq!(m.group(g).unwrap().active(), Some(*a));
    m.close_tab(*a, &[], clean).unwrap();
    assert_eq!(m.group(g).unwrap().active(), Some(*c));
    m.activate_tab(*b).unwrap();
    m.close_tab(*b, &[], clean).unwrap();
    assert_eq!(m.group(g).unwrap().active(), Some(*c));
    m.close_tab(*c, &[], clean).unwrap();
    assert_eq!(m.group(g).unwrap().active(), None);
    assert_eq!(m.working_copy_count(), 0);
    assert!(m.validate());
}

#[test]
fn reorder_preserves_identity_clamps_index() {
    // Adapted from Multiple Editors - move editor.
    let mut m = EditorGroups::new();
    let g = m.active_group();
    let a = m.new_untitled(g, active()).unwrap().tab;
    let b = m.new_untitled(g, active()).unwrap().tab;
    m.move_tab(a, g, at(1)).unwrap();
    assert_eq!(ordered(&m, g), [b, a]);
    let c = m.new_untitled(g, active()).unwrap().tab;
    let d = m.new_untitled(g, active()).unwrap().tab;
    let e = m.new_untitled(g, active()).unwrap().tab;
    m.move_tab(d, g, at(0)).unwrap();
    assert_eq!(ordered(&m, g), [d, b, a, c, e]);
    m.move_tab(d, g, at(3)).unwrap();
    m.move_tab(b, g, at(1)).unwrap();
    assert_eq!(ordered(&m, g), [a, b, c, d, e]);
    m.move_tab(e, g, at(0)).unwrap();
    m.move_tab(a, g, at(usize::MAX)).unwrap();
    assert_eq!(ordered(&m, g), [e, b, c, d, a]);
    assert!(m.validate());
}

#[test]
fn cross_group_move_and_existing_input_dedup() {
    // Adapted from Multiple Editors - move editor across groups, including a
    // destination already containing the same input.
    let mut m = EditorGroups::new();
    let a = m.active_group();
    let x = m.new_untitled(a, active()).unwrap();
    let y = m.new_untitled(a, active()).unwrap();
    let b = m
        .split(a, Direction::Right, SplitMode::Empty)
        .unwrap()
        .group;
    let z = m.new_untitled(b, active()).unwrap();
    let moved = m.move_tab(z.tab, a, at(1)).unwrap();
    assert_eq!(moved.tab, z.tab);
    assert_eq!(ordered(&m, a), [x.tab, z.tab, y.tab]);
    assert!(ordered(&m, b).is_empty());
    let duplicate = m.copy_tab(y.tab, b, active()).unwrap();
    assert_ne!(duplicate.tab, y.tab);
    assert_eq!(duplicate.working_copy, y.working_copy);
    let moved = m.move_tab(duplicate.tab, a, at(0)).unwrap();
    assert_eq!(moved.tab, y.tab);
    assert_eq!(moved.removed_duplicate, Some(duplicate.tab));
    assert_eq!(ordered(&m, a), [y.tab, x.tab, z.tab]);
    assert_eq!(m.working_copy_count(), 3);
    assert!(m.validate());
}

#[test]
fn shared_working_copy_dirty_references_and_last_close_guard() {
    // Clone/split creates a new view, never a new text model.
    let mut m = EditorGroups::new();
    let a = m.active_group();
    let key = Path::new("/synthetic/project/a.rs");
    let original = m.open_file(a, key, active()).unwrap();
    let repeated = m.open_file(a, key, active()).unwrap();
    assert_eq!(repeated.tab, original.tab);
    assert!(!repeated.created_copy && !repeated.created_tab);
    let b = m
        .split(a, Direction::Right, SplitMode::ActiveTab)
        .unwrap()
        .group;
    let second = m.group(b).unwrap().tabs()[0];
    assert_ne!(second.id, original.tab);
    assert_eq!(second.working_copy, original.working_copy);
    // Synthetic app-owned model store, one entry per working-copy ID.
    let mut actual = BTreeMap::from([(original.working_copy, String::from("first"))]);
    actual
        .get_mut(&second.working_copy)
        .unwrap()
        .push_str(" edit");
    assert_eq!(actual[&original.working_copy], "first edit");
    assert_eq!(actual.len(), 1);
    assert_eq!(m.reference_count(original.working_copy), 2);
    let closed = m
        .close_tab(original.tab, &[], |_| panic!("not the last reference"))
        .unwrap();
    assert!(closed.released_copies.is_empty());
    assert_eq!(m.reference_count(original.working_copy), 1);
    let blockers = required(m.close_tab(second.id, &[], dirty).unwrap_err());
    assert_eq!(blockers[0].working_copy, original.working_copy);
    assert!(m.tab(second.id).is_some());
    assert_eq!(actual[&original.working_copy], "first edit");
    // Approval for an older revision must not discard a later edit.
    let later = |_: WorkingCopyId| {
        Some(WorkingCopyState {
            dirty: true,
            epoch: 6,
        })
    };
    let changed = required(m.close_tab(second.id, &blockers, later).unwrap_err());
    assert_eq!(changed[0].epoch, 6);
    assert!(m.tab(second.id).is_some());
    let receipt = m.close_tab(second.id, &changed, later).unwrap();
    assert_eq!(receipt.released_copies, [original.working_copy]);
    actual.remove(&receipt.released_copies[0]);
    assert!(actual.is_empty());
    assert_eq!(m.working_copy_count(), 0);
    assert!(m.file_copy(key).is_none() && m.validate());
}

#[test]
fn batch_close_is_atomic_and_rechecks_live_state() {
    let mut m = EditorGroups::new();
    let a = m.active_group();
    let x = m.new_untitled(a, active()).unwrap();
    let y = m.new_untitled(a, active()).unwrap();
    let b = m
        .split(a, Direction::Right, SplitMode::AllTabs)
        .unwrap()
        .group;
    let x2 = m.group(b).unwrap().tab_for(x.working_copy).unwrap();
    let y2 = m.group(b).unwrap().tab_for(y.working_copy).unwrap();
    let state = |id| {
        if id == x.working_copy {
            clean(id)
        } else {
            dirty(id)
        }
    };
    let all = [x.tab, y.tab, x2, y2];
    let order_a = ordered(&m, a);
    let order_b = ordered(&m, b);
    let layout = m.layout().clone();
    let blockers = required(m.close_tabs(&all, &[], state).unwrap_err());
    assert_eq!(blockers.len(), 1);
    assert_eq!(blockers[0].working_copy, y.working_copy);
    assert_eq!((ordered(&m, a), ordered(&m, b)), (order_a, order_b));
    assert_eq!(m.layout(), &layout);
    assert_eq!(m.tab_count(), 4);
    assert!(matches!(
        m.close_tabs(&all, &blockers, |_| None),
        Err(Error::MissingWorkingCopyState(_))
    ));
    assert_eq!(m.tab_count(), 4);
    let receipt = m.close_tabs(&all, &blockers, state).unwrap();
    assert_eq!(receipt.released_copies, [x.working_copy, y.working_copy]);
    assert_eq!(m.tab_count(), 0);
    assert!(m.validate());
}

#[test]
fn explicit_save_as_identity_links_all_views_and_rejects_collision() {
    let mut m = EditorGroups::new();
    let a = m.active_group();
    let x = m.new_untitled(a, active()).unwrap();
    let y = m
        .open_file(a, Path::new("/synthetic/other"), active())
        .unwrap();
    let b = m
        .split(a, Direction::Right, SplitMode::AllTabs)
        .unwrap()
        .group;
    let view = m.group(b).unwrap().tab_for(x.working_copy).unwrap();
    assert_eq!(
        m.can_bind_file(x.working_copy, Path::new("/synthetic/other")),
        Err(Error::ResourceConflict(y.working_copy))
    );
    assert_eq!(m.resource(x.working_copy), Some(&Resource::Untitled));
    let saved = Path::new("/synthetic/saved.rs");
    m.can_bind_file(x.working_copy, saved).unwrap();
    m.bind_file_after_save(x.working_copy, saved).unwrap();
    let opened = m.open_file(b, saved, active()).unwrap();
    assert_eq!(opened.tab, view);
    assert_eq!(opened.working_copy, x.working_copy);
    assert!(!opened.created_copy);
    let rename = Path::new("/synthetic/renamed.rs");
    m.bind_file_after_save(x.working_copy, rename).unwrap();
    assert!(m.file_copy(saved).is_none());
    assert_eq!(m.file_copy(rename), Some(x.working_copy));
    assert_eq!(m.reference_count(x.working_copy), 2);
    assert!(m.validate());
}

#[test]
fn split_grid_resize_and_group_removal_merges_refs() {
    let mut m = EditorGroups::new();
    let a = m.active_group();
    let x = m.new_untitled(a, active()).unwrap();
    let right = m.split(a, Direction::Right, SplitMode::ActiveTab).unwrap();
    let below = m
        .split(right.group, Direction::Down, SplitMode::Empty)
        .unwrap();
    let left = m.split(a, Direction::Left, SplitMode::Empty).unwrap();
    assert_eq!(
        m.layout().groups(),
        [left.group, a, right.group, below.group]
    );
    m.resize_split(right.split, 625).unwrap();
    let Layout::Split {
        axis,
        first_per_mille,
        ..
    } = m.layout()
    else {
        panic!()
    };
    assert_eq!((*axis, *first_per_mille), (Axis::Horizontal, 625));
    let layout = m.layout().clone();
    assert_eq!(m.resize_split(right.split, 0), Err(Error::InvalidRatio));
    assert_eq!(m.layout(), &layout);
    assert_eq!(m.remove_empty_group(a), Err(Error::GroupNotEmpty));
    let unique = m.new_untitled(right.group, active()).unwrap();
    let merged = m.merge_group(right.group, a).unwrap();
    assert!(merged
        .iter()
        .any(|result| result.working_copy == unique.working_copy));
    assert_eq!(m.reference_count(x.working_copy), 1);
    assert_eq!(m.reference_count(unique.working_copy), 1);
    assert_eq!(m.layout().groups(), [left.group, a, below.group]);
    m.remove_empty_group(below.group).unwrap();
    m.remove_empty_group(left.group).unwrap();
    assert_eq!(m.layout(), &Layout::Group(a));
    assert_eq!(m.remove_group(a), Err(Error::LastGroup));
    assert!(m.validate());
}

#[test]
fn close_group_guard_and_root_retention() {
    let mut m = EditorGroups::new();
    let root = m.active_group();
    let tab = m.new_untitled(root, active()).unwrap();
    let other = m
        .split(root, Direction::Down, SplitMode::Empty)
        .unwrap()
        .group;
    let before = m.layout().clone();
    assert!(matches!(
        m.close_group(root, &[], dirty),
        Err(Error::NeedsDiscard(_))
    ));
    assert_eq!(m.layout(), &before);
    m.close_group(other, &[], clean).unwrap();
    assert_eq!(m.layout(), &Layout::Group(root));
    // Saved document now clean; prior dirty veto need not discard anything.
    let receipt = m.close_group(root, &[], clean).unwrap();
    assert_eq!(receipt.released_copies, [tab.working_copy]);
    assert_eq!(m.group_count(), 1);
    assert!(m.validate());
}

#[test]
fn stale_ids_and_approvals_cannot_cross_model_replacement() {
    let mut old = EditorGroups::new();
    let a = old.new_untitled(old.active_group(), active()).unwrap();
    let approvals = required(old.close_tab(a.tab, &[], dirty).unwrap_err());
    let mut new = EditorGroups::new();
    let b = new.new_untitled(new.active_group(), active()).unwrap();
    assert_ne!(a.tab, b.tab);
    assert_ne!(a.working_copy, b.working_copy);
    assert_eq!(
        new.close_tab(a.tab, &approvals, dirty),
        Err(Error::UnknownTab(a.tab))
    );
    assert!(matches!(
        new.close_tab(b.tab, &approvals, dirty),
        Err(Error::NeedsDiscard(_))
    ));
    assert_eq!(new.tab_count(), 1);
    assert!(new.validate());
}

#[test]
fn capacities_invalid_paths_and_atomic_split() {
    let mut m = EditorGroups::new();
    let g = m.active_group();
    for path in [
        "relative.rs",
        "/synthetic/../file.rs",
        "/",
        "/synthetic/\0bad",
    ] {
        assert_eq!(
            m.open_file(g, Path::new(path), active()),
            Err(Error::InvalidResource)
        );
    }
    for _ in 0..MAX_TABS {
        m.new_untitled(g, active()).unwrap();
    }
    let tabs = ordered(&m, g);
    assert!(matches!(
        m.split(g, Direction::Right, SplitMode::AllTabs),
        Err(Error::Capacity("tab"))
    ));
    assert_eq!(m.group_count(), 1);
    assert_eq!(ordered(&m, g), tabs);
    for _ in 1..MAX_GROUPS {
        m.split(g, Direction::Up, SplitMode::Empty).unwrap();
    }
    let layout = m.layout().clone();
    assert_eq!(
        m.split(g, Direction::Left, SplitMode::Empty),
        Err(Error::Capacity("group"))
    );
    assert_eq!(m.layout(), &layout);
    assert!(m.validate());
}

#[test]
fn deterministic_mixed_operations_keep_invariants() {
    let mut m = EditorGroups::new();
    let mut seed = 73u64;
    for _ in 0..2_000 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let groups = m.layout().groups();
        let g = groups[((seed >> 20) as usize) % groups.len()];
        let target = groups[((seed >> 32) as usize) % groups.len()];
        let tabs = ordered(&m, g);
        let choice = tabs
            .get(((seed >> 40) as usize) % tabs.len().max(1))
            .copied();
        match seed % 7 {
            0 => {
                let _ = m.new_untitled(g, active());
            }
            1 => {
                let _ = m.split(g, Direction::Right, SplitMode::ActiveTab);
            }
            2 => {
                if let Some(tab) = choice {
                    let _ = m.copy_tab(tab, target, active());
                }
            }
            3 => {
                if let Some(tab) = choice {
                    let _ = m.move_tab(tab, target, at(1));
                }
            }
            4 => {
                if let Some(tab) = choice {
                    let _ = m.close_tab(tab, &[], clean);
                }
            }
            5 => {
                let _ = m.remove_group(g);
            }
            _ => {
                let _ = m.activate_group(g);
            }
        }
        assert!(m.validate());
    }
}

fn run_fractions(layout:&Layout,axis:Axis,weight:f64,out:&mut Vec<f64>,ids:&mut Vec<SplitId>){
    match layout{
        Layout::Split{id,axis:own,first_per_mille,first,second}if *own==axis=>{
            let r=f64::from(*first_per_mille)/1000.;
            run_fractions(first,axis,weight*r,out,ids);ids.push(*id);
            run_fractions(second,axis,weight*(1.-r),out,ids);
        }
        _=>out.push(weight),
    }
}
#[test]
fn distribute_same_axis_siblings_preserves_divider_ids_and_equal_remove(){
    let mut m=EditorGroups::new();let a=m.active_group();
    let b=m.split_with_sizing(a,Direction::Right,SplitMode::Empty,SplitSizing::Distribute).unwrap();
    let c=m.split_with_sizing(b.group,Direction::Right,SplitMode::Empty,SplitSizing::Distribute).unwrap();
    assert_eq!(m.layout().groups(),[a,b.group,c.group]);
    let mut sizes=vec![];let mut dividers=vec![];
    run_fractions(m.layout(),Axis::Horizontal,1.,&mut sizes,&mut dividers);
    assert_eq!(dividers,[b.split,c.split]);
    assert!(sizes.iter().all(|v|(*v-1./3.).abs()<0.001));
    m.resize_split(b.split,580).unwrap();
    m.distribute_split_run(c.split).unwrap();
    sizes.clear();dividers.clear();run_fractions(m.layout(),Axis::Horizontal,1.,&mut sizes,&mut dividers);
    assert_eq!(dividers,[b.split,c.split]);
    assert!(sizes.iter().all(|v|(*v-1./3.).abs()<0.001));
    m.remove_empty_group(b.group).unwrap();
    sizes.clear();dividers.clear();run_fractions(m.layout(),Axis::Horizontal,1.,&mut sizes,&mut dividers);
    assert_eq!(m.layout().groups(),[a,c.group]);
    assert_eq!(sizes,[0.5,0.5]);
    assert!(m.validate());
}
#[test]
fn distribute_run_keeps_orthogonal_branch_and_capacity_ratios_valid(){
    let mut m=EditorGroups::new();let a=m.active_group();
    let b=m.split_with_sizing(a,Direction::Right,SplitMode::Empty,SplitSizing::Distribute).unwrap();
    let down=m.split(b.group,Direction::Down,SplitMode::Empty).unwrap();
    m.resize_split(down.split,720).unwrap();
    let c=m.split_with_sizing(a,Direction::Left,SplitMode::Empty,SplitSizing::Distribute).unwrap();
    assert_eq!(m.layout().groups(),[c.group,a,b.group,down.group]);
    let orthogonal=m.layout().axis_run_for_split(down.split).unwrap();
    assert!(matches!(orthogonal,Layout::Split{id,axis:Axis::Vertical,first_per_mille:720,..}if *id==down.split));
    while m.group_count()<MAX_GROUPS {
        m.split_with_sizing(a,Direction::Right,SplitMode::Empty,SplitSizing::Distribute).unwrap();
        assert!(m.validate());
    }
    let mut sizes=vec![];let mut dividers=vec![];
    run_fractions(m.layout(),Axis::Horizontal,1.,&mut sizes,&mut dividers);
    assert_eq!(sizes.len(),MAX_GROUPS-1);
    assert!(sizes.iter().all(|v|(*v-1./sizes.len() as f64).abs()<0.002));
}

#[test]
fn measured_multi_divider_resize_is_atomic_when_any_identity_stale_or_invalid(){
    let mut m=EditorGroups::new();let a=m.active_group();
    let b=m.split(a,Direction::Right,SplitMode::Empty).unwrap();
    let c=m.split(b.group,Direction::Right,SplitMode::Empty).unwrap();
    let mut other=EditorGroups::new();let x=other.active_group();
    let stale=other.split(x,Direction::Right,SplitMode::Empty).unwrap().split;
    let before=m.layout().clone();
    assert_eq!(m.resize_splits(&[(b.split,610),(stale,450)]),Err(Error::UnknownSplit(stale)));
    assert_eq!(m.layout(),&before);
    assert_eq!(m.resize_splits(&[(b.split,610),(c.split,0)]),Err(Error::InvalidRatio));
    assert_eq!(m.layout(),&before);
    m.resize_splits(&[(b.split,610),(c.split,450)]).unwrap();
    assert_ne!(m.layout(),&before);
    assert!(m.validate());
}

#[test]
fn rehome_group_at_edge_preserves_exact_identity_and_dirty_reference_without_new_capacity(){
    let mut m=EditorGroups::new();let a=m.active_group();
    let x=m.new_untitled(a,active()).unwrap();
    let b=m.split(a,Direction::Right,SplitMode::Empty).unwrap();
    let y=m.new_untitled(b.group,active()).unwrap();
    let c=m.split(b.group,Direction::Right,SplitMode::Empty).unwrap();
    let before=m.group_count();
    let stale=EditorGroups::new().active_group();
    let layout=m.layout().clone();
    assert_eq!(m.move_group_adjacent(a,stale,Direction::Down,SplitSizing::Split),Err(Error::UnknownGroup(stale)));
    assert_eq!(m.layout(),&layout);
    m.move_group_adjacent(a,c.group,Direction::Right,SplitSizing::Distribute).unwrap();
    assert_eq!(m.layout().groups(),[b.group,c.group,a]);
    assert_eq!(m.group_count(),before);
    assert_eq!(m.active_group(),a);
    assert_eq!(m.group(a).unwrap().active(),Some(x.tab));
    assert_eq!(m.group(b.group).unwrap().active(),Some(y.tab));
    assert_eq!(m.reference_count(x.working_copy),1);
    assert_eq!(m.reference_count(y.working_copy),1);
    assert!(m.validate());
}
