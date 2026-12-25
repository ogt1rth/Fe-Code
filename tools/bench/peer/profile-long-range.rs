use fe_buffer::{Document,Position};
use ropey::Rope;
use std::{hint::black_box,time::Instant};
fn batch<T>(mut f:impl FnMut()->T) -> f64 {
    for _ in 0..4 { black_box(f()); }
    let t=Instant::now();
    for _ in 0..128 { black_box(f()); }
    t.elapsed().as_secs_f64()*1e6/128.0
}
fn main(){
    let source=std::fs::read_to_string(std::env::args().nth(1).unwrap()).unwrap();
    let doc=Document::from(source.as_str());
    let rope=Rope::from_str(&source);
    let rows=40000usize;let line=rows/4;
    assert_eq!(doc.line_count(),rows);
    let prefix=format!("ROW_{line:06}_ λ🦀e\u{301} tail").encode_utf16().count();
    let positions=(0..256).map(|i|{let col=prefix+4*((i*997)%8000);(Position{line,utf16_column:col},Position{line,utf16_column:col+64})}).collect::<Vec<_>>();
    let checked=positions.iter().map(|&(a,b)|doc.position_range_to_bytes(a,b).unwrap()).collect::<Vec<_>>();
    let expected=" λ🦀".repeat(16);
    for span in &checked {assert_eq!(doc.text_in_bytes(span.clone()).unwrap(),expected);}
    let raw_start=rope.line_to_char(line);
    let origin=rope.char_to_utf16_cu(raw_start);
    let globals=positions.iter().map(|(a,_)|origin+a.utf16_column).collect::<Vec<_>>();
    let scalars=globals.iter().map(|&u|rope.utf16_cu_to_char(u)).collect::<Vec<_>>();
    for (&s,r) in scalars.iter().zip(&checked){assert_eq!(rope.char_to_byte(s),r.start);}
    for trial in 0..3 {
        let starts=batch(||positions.iter().map(|&(a,_)|doc.position_to_byte(black_box(a)).unwrap()).collect::<Vec<_>>());
        let ranges=batch(||positions.iter().map(|&(a,b)|doc.position_range_to_bytes(black_box(a),black_box(b)).unwrap()).collect::<Vec<_>>());
        let reads=batch(||checked.iter().map(|r|doc.text_in_bytes(black_box(r.clone())).unwrap()).collect::<Vec<_>>());
        let full=batch(||positions.iter().map(|&(a,b)|doc.text_in_bytes(doc.position_range_to_bytes(black_box(a),black_box(b)).unwrap()).unwrap()).collect::<Vec<_>>());
        let origins=batch(||positions.iter().map(|&(a,_)|{
            let (leaf,_,c,l)=rope.get_chunk_at_line_break(black_box(a.line)).unwrap();
            let local=ropey::str_utils::line_to_byte_idx(leaf,a.line-l);
            let c=c+ropey::str_utils::byte_to_char_idx(leaf,local);
            rope.char_to_utf16_cu(c)
        }).collect::<Vec<_>>());
        let targets=batch(||globals.iter().map(|&u|rope.try_utf16_cu_to_char(black_box(u)).unwrap()).collect::<Vec<_>>());
        let bytes=batch(||scalars.iter().map(|&scalar|{
            let (chunk,b,c,l)=rope.get_chunk_at_char(black_box(scalar)).unwrap();
            let rel=ropey::str_utils::char_to_byte_idx(chunk,scalar-c);
            assert_eq!(l+ropey::str_utils::byte_to_line_idx(chunk,rel),line);
            b+rel
        }).collect::<Vec<_>>());
        println!("{{\"trial\":{trial},\"start_us\":{starts:.3},\"range_only_us\":{ranges:.3},\"copy_only_us\":{reads:.3},\"full_us\":{full:.3},\"line_origin_us\":{origins:.3},\"target_utf16_to_scalar_us\":{targets:.3},\"scalar_to_checked_leaf_byte_us\":{bytes:.3}}}");
    }
}
