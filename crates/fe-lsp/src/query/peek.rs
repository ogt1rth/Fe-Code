//! Bounded source excerpt for a location already verified in the caller's
//! shared Document. No URI, filesystem, process, index or editor-side action.
use super::*;
use std::ops::Range as Bytes;
const CONTEXT_BEFORE:usize=2;
const ROWS:usize=7;
const COLS:usize=160;
const LEFT_CONTEXT:usize=36;
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct PeekLine{
    /// Zero-based source line, with no synthetic rows or line endings.
    pub line:usize,
    /// Scalar column at which this bounded view starts.
    pub first_column:usize,
    pub text:String,
    /// A byte range of the displayed UTF-8 text, including an empty caret
    /// match when the provider returned a zero-width selection.
    pub highlight:Option<Bytes<usize>>,
    pub truncated_left:bool,pub truncated_right:bool,
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct PeekExcerpt{pub rows:Vec<PeekLine>,pub target_continues:bool}
fn local_byte(text:&str,scalar:usize)->usize{text.char_indices().nth(scalar).map_or(text.len(),|(i,_)|i)}
pub(crate) fn excerpt(doc:&Document,selection:Bytes<usize>)->Option<PeekExcerpt>{
    if selection.start>selection.end{return None;}
    let a=doc.byte_to_position(selection.start).ok()?;let b=doc.byte_to_position(selection.end).ok()?;
    let first_char=doc.byte_to_char(selection.start).ok()?;let last_char=doc.byte_to_char(selection.end).ok()?;
    let first_line=a.line.saturating_sub(CONTEXT_BEFORE).min(doc.line_count().saturating_sub(ROWS));
    let end_line=first_line.saturating_add(ROWS).min(doc.line_count());
    let mut rows=Vec::with_capacity(end_line-first_line);
    for line in first_line..end_line{
        let len=doc.line_chars(line)?;let start=doc.line_start_char(line)?;
        let target_col=if line==a.line{first_char.checked_sub(start)?}else{0};
        let first_column=target_col.saturating_sub(LEFT_CONTEXT).min(len.saturating_sub(COLS));
        let to=(first_column+COLS).min(len);
        let text=doc.line_segment(line,first_column,COLS)?;
        let min=start+first_column;let max=start+to;
        let lo=first_char.max(min);let hi=last_char.min(max);
        let highlight=if lo<hi||(selection.is_empty()&&line==a.line&&lo==hi){
            Some(local_byte(&text,lo-min)..local_byte(&text,hi-min))
        }else{None};
        rows.push(PeekLine{line,first_column,text,highlight,truncated_left:first_column>0,truncated_right:to<len});
    }
    Some(PeekExcerpt{rows,target_continues:b.line>=end_line})
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn preview_long_utf16_target_shows_the_exact_emoji_in_a_bounded_logical_line(){
        let full=format!("one\r\n{}😄rest\nlast","x".repeat(18_000));
        let d=Document::from(full.as_str());let start=full.find('😄').unwrap();
        let view=excerpt(&d,start..start+4).unwrap();let row=&view.rows[1];assert_eq!(row.line,1);
        assert!(row.truncated_left);assert!(!row.truncated_right);assert!(row.text.chars().count()<=COLS);
        assert_eq!(&row.text[row.highlight.clone().unwrap()],"😄");assert_eq!(view.rows[0].text,"one");
        assert!(excerpt(&d,start+1..start+4).is_none());assert!(excerpt(&d,4..5).is_none());
    }
    #[test]fn zero_width_last_line_and_multiline_continuation_are_explicit(){
        let src=(0..20).map(|i|format!("{i}\n")).collect::<String>();let d=Document::from(src.as_str());
        let v=excerpt(&d,0..src.len()).unwrap();assert_eq!(v.rows.len(),ROWS);assert!(v.target_continues);
        let caret=excerpt(&d,src.len()..src.len()).unwrap();let row=caret.rows.last().unwrap();
        assert_eq!(row.line,20);assert_eq!(row.text,"");assert_eq!(row.highlight,Some(0..0));
    }
}
