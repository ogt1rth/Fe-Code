//! Changed-region line alignment for the native Git diff editor. This is
//! a deliberately bounded display of the real unified patch, not an
//! algorithm that fabricates unseen unchanged source lines.
use super::{Row, Style};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Numbers {
    pub old: Option<u32>,
    pub new: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cell {
    pub row: usize,
    pub number: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Visual {
    Meta(usize),
    Pair {
        left: Option<Cell>,
        right: Option<Cell>,
    },
}

struct Logical {
    from: usize,
    until: usize,
    number: u32,
}

pub(super) struct Aligned {
    pub rows: Vec<Visual>,
    pub hunks: Vec<usize>,
    pub numbers: Vec<Numbers>,
}

fn hunk_starts(header: &str) -> Option<(u32, u32)> {
    let mut words = header.split_ascii_whitespace();
    if words.next()? != "@@" { return None; }
    let range = |word: &str, sign| {
        word.strip_prefix(sign)?.split(',').next()?.parse::<u32>().ok()
    };
    Some((range(words.next()?, '-')?, range(words.next()?, '+')?))
}

fn cells(line: &Logical) -> impl Iterator<Item = Cell> + '_ {
    (line.from..line.until).enumerate().map(|(i, row)| Cell {
        row, number: (i == 0).then_some(line.number),
    })
}

fn flush(result: &mut Aligned, removed: &mut Vec<Logical>, added: &mut Vec<Logical>) {
    for i in 0..removed.len().max(added.len()) {
        let a = removed.get(i);
        let b = added.get(i);
        let mut left = a.into_iter().flat_map(cells);
        let mut right = b.into_iter().flat_map(cells);
        loop {
            let l = left.next();
            let r = right.next();
            if l.is_none() && r.is_none() { break; }
            result.rows.push(Visual::Pair{left:l,right:r});
        }
    }
    removed.clear();
    added.clear();
}

impl Aligned {
    pub(super) fn new(text: &str, rows: &[Row]) -> Self {
        let mut result = Self {rows:Vec::new(),hunks:Vec::new(),numbers:vec![Numbers::default();rows.len()]};
        let (mut old_no,mut new_no)=(0u32,0u32);
        let mut active=false;
        let (mut removed,mut added)=(Vec::new(),Vec::new());
        let mut i=0;
        while i < rows.len() {
            let row=&rows[i];
            let line=&text[row.start as usize..row.end as usize];
            let mut until=i+1;
            while rows.get(until).is_some_and(|r|r.continuation){until+=1;}
            match row.style {
                Style::Hunk => {
                    flush(&mut result,&mut removed,&mut added);
                    result.hunks.push(result.rows.len());
                    if let Some((a,b))=hunk_starts(line){old_no=a;new_no=b;active=true;}else{active=false;}
                    result.rows.extend((i..until).map(Visual::Meta));
                }
                Style::Removed if active => {
                    result.numbers[i].old=Some(old_no);
                    removed.push(Logical{from:i,until,number:old_no});
                    old_no=old_no.saturating_add(1);
                }
                Style::Added if active => {
                    result.numbers[i].new=Some(new_no);
                    added.push(Logical{from:i,until,number:new_no});
                    new_no=new_no.saturating_add(1);
                }
                Style::Plain if active && line.starts_with(' ') => {
                    flush(&mut result,&mut removed,&mut added);
                    result.numbers[i]=Numbers{old:Some(old_no),new:Some(new_no)};
                    for k in i..until {
                        result.rows.push(Visual::Pair{
                            left:Some(Cell{row:k,number:(k==i).then_some(old_no)}),
                            right:Some(Cell{row:k,number:(k==i).then_some(new_no)}),
                        });
                    }
                    old_no=old_no.saturating_add(1);
                    new_no=new_no.saturating_add(1);
                }
                _ => {
                    flush(&mut result,&mut removed,&mut added);
                    if row.style==Style::Header {active=false;}
                    result.rows.extend((i..until).map(Visual::Meta));
                }
            }
            i=until;
        }
        flush(&mut result,&mut removed,&mut added);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scm_panel::preview::{Kind,Preview};
    #[test]
    fn coordinates_align_replacements_context_insertions_and_deletions() {
        let p=Preview::new("diff --git a/f b/f\n@@ -9,4 +20,3 @@\n context\n-old a\n-old b\n+new a\n tail\n@@ -30,0 +40,1 @@\n+append\n".into(),Kind::Unified);
        let a=Aligned::new(&p.text,&p.rows);
        assert_eq!(a.hunks.len(),2);
        let mut pairs=a.rows.iter().filter_map(|r|match r{Visual::Pair{left,right}=>Some((*left,*right)),_=>None});
        let format=|cell:Option<Cell>| cell.map(|c|(c.number,p.row_text(&p.rows[c.row])));
        let (l,r)=pairs.next().unwrap();
        assert_eq!((format(l),format(r)),(Some((Some(9)," context")),Some((Some(20)," context"))));
        let (l,r)=pairs.next().unwrap();
        assert_eq!((format(l),format(r)),(Some((Some(10),"-old a")),Some((Some(21),"+new a"))));
        let (l,r)=pairs.next().unwrap();
        assert_eq!((format(l),format(r)),(Some((Some(11),"-old b")),None));
        let (l,r)=pairs.next().unwrap();
        assert_eq!((format(l),format(r)),(Some((Some(12)," tail")),Some((Some(22)," tail"))));
        let (l,r)=pairs.next().unwrap();
        assert_eq!((format(l),format(r)),(None,Some((Some(40),"+append"))));
    }

    #[test]
    fn unicode_continuation_rows_dont_increment_source_lines() {
        let long="🙂".repeat(1200);
        let p=Preview::new(format!("@@ -1 +1 @@\n-{long}\n+short\n"),Kind::Unified);
        let a=Aligned::new(&p.text,&p.rows);
        let left:Vec<_>=a.rows.iter().filter_map(|r|match r{
            Visual::Pair{left,..}=>*left,_=>None}).collect();
        assert!(left.len()>1);
        assert_eq!(left[0].number,Some(1));
        assert!(left[1..].iter().all(|c|c.number.is_none()));
        assert_eq!(left.iter().map(|c|p.row_text(&p.rows[c.row])).collect::<String>(),format!("-{long}"));
    }
}
