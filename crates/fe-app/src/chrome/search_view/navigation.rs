//! The visible rows of Search's grouped file/match tree, independent from IO.
//! Cursor identities are indices in one published result set; submitting a new
//! search or workspace resets the cursor. Navigation never creates new paths.
use std::{collections::BTreeSet,ops::Range};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Row { File(usize), Match(usize) }
#[derive(Clone,Copy)]
pub(super) enum Key { Up,Down,Home,End,Left,Right,Activate }

pub(super) fn rebuild(groups:&[Range<usize>], folded:&BTreeSet<usize>, rows:&mut Vec<Row>) {
    rows.clear();
    for group in groups {
        rows.push(Row::File(group.start));
        if !folded.contains(&group.start) { rows.extend(group.clone().map(Row::Match)); }
    }
}

pub(super) fn move_cached(rows:&[Row],groups:&[Range<usize>],folded:&mut BTreeSet<usize>,cursor:&mut Option<Row>,key:Key)->Option<usize> {
    let Some(first)=rows.first().copied() else { *cursor=None; return None; };
    let previous=cursor.and_then(|r|rows.iter().position(|x|*x==r));
    let n=previous.unwrap_or(0);
    let row=rows[n];
    *cursor=Some(match key {
        Key::Up=>rows[n.saturating_sub(1)],
        Key::Down=>if previous.is_some() { rows[(n+1).min(rows.len()-1)] } else {first},
        Key::Home=>first,
        Key::End=>*rows.last().expect("nonempty"),
        Key::Right=>match row {
            Row::File(start) if folded.remove(&start)=>row,
            Row::File(start)=>Row::Match(start),
            _=>row
        },
        Key::Left=>match row {
            Row::File(start)=>{ folded.insert(start); row }
            Row::Match(index)=>Row::File(groups.iter().find(|g|g.contains(&index)).expect("visible match").start),
        },
        Key::Activate=>match row {
            Row::File(start)=>{if !folded.remove(&start) {folded.insert(start);} row}
            Row::Match(i)=>return Some(i),
        }
    });
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn nav(groups:&[Range<usize>],folded:&mut BTreeSet<usize>,cursor:&mut Option<Row>,key:Key)->Option<usize> {
        let mut rows=Vec::new();
        rebuild(groups,folded,&mut rows);
        move_cached(&rows,groups,folded,cursor,key)
    }
    #[test]
    fn arrows_skip_folded_results_and_enter_opens_only_the_focused_match() {
        let groups=[0..2,2..5];
        let (mut folded,mut row)=(BTreeSet::new(),None);
        for (key,next) in [(Key::Down,Row::File(0)),(Key::Left,Row::File(0)),(Key::Down,Row::File(2)),
            (Key::Right,Row::Match(2)),(Key::End,Row::Match(4)),(Key::Left,Row::File(2)),(Key::Up,Row::File(0)),
            (Key::Right,Row::File(0)),(Key::Right,Row::Match(0)),(Key::Down,Row::Match(1))] {
            assert_eq!(nav(&groups,&mut folded,&mut row,key),None);
            assert_eq!(row,Some(next));
        }
        assert_eq!(nav(&groups,&mut folded,&mut row,Key::Activate),Some(1));
        assert_eq!(nav(&[],&mut folded,&mut row,Key::Home),None);
        assert_eq!(row,None);
    }
}
