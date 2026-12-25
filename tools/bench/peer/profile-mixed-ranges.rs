use fe_buffer::{Document,Position};
use std::{hint::black_box,time::Instant};
fn median_us(mut vals:Vec<f64>)->f64{vals.sort_by(f64::total_cmp);vals[vals.len()/2]}
fn p(line:usize,col:usize)->Position{Position{line,utf16_column:col}}
fn run(doc:&Document, pos:&[(Position,Position)],expected:&str) {
    let got=pos.iter().map(|&(a,b)|doc.text_in_bytes(doc.position_range_to_bytes(a,b).unwrap()).unwrap()).collect::<Vec<_>>();
    assert!(got.iter().all(|s|s==expected));black_box(got);
}
fn timed<T>(f:impl FnOnce()->T)->f64{let t=Instant::now();black_box(f());t.elapsed().as_secs_f64()*1e6}
fn main(){
    let source=std::fs::read_to_string(std::env::args().nth(1).unwrap()).unwrap();
    let row=10000;
    let prefix=format!("ROW_{row:06}_ λ🦀e\u{301} tail").encode_utf16().count();
    // Exact official range sequence, cold cache for every measurement.
    let positions=(0..256).map(|i|{let a=prefix+4*((i*997)%8000);(p(row,a),p(row,a+64))}).collect::<Vec<_>>();
    let expected=" λ🦀".repeat(16);
    for n in [1,4,8,16,32,256]{
        let mut v=vec![];
        for _ in 0..32 {
            let d=Document::from(source.as_str());
            v.push(timed(||run(&d,&positions[..n],&expected)));
        }
        println!("{{\"kind\":\"cold\",\"queries\":{n},\"median_us\":{:.3}}}",median_us(v));
    }

    // Short ASCII lines with ordinary code-style punctuation and offsets;
    // identical scalar-aligned range results checked independent of the engine.
    let line="let something = ascii_value + other_value; // ordinary code".repeat(2);
    let ascii=Document::from([line.as_str();4096].join("\n"));
    let as_pos=(0..1024).map(|i|{let a=(i*17)%80;let len=(i%2+1)*16;(p((i*997)%4096,a),p((i*997)%4096,a+len))}).collect::<Vec<_>>();
    let ascii_one=|| {
        for &(a,b) in &as_pos {
            let r=ascii.position_range_to_bytes(black_box(a),black_box(b)).unwrap();
            assert_eq!(ascii.text_in_bytes(r).unwrap(),line[a.utf16_column..b.utf16_column]);
        }
    };
    let mut v=vec![];for _ in 0..24{v.push(timed(ascii_one));}
    println!("{{\"kind\":\"short_ascii\",\"queries\":1024,\"median_us\":{:.3}}}",median_us(v));

    // Alternating long rows must not silently assume a single cached row.
    let block=" λ🦀".repeat(8192);
    let mixed=Document::from(format!("{block}\r\nshort\n{block}"));
    let alternating=(0..256).map(|i|{let a=4*((i*997)%8000);let line=if i%2==0 {0}else{2};(p(line,a),p(line,a+64))}).collect::<Vec<_>>();
    let mut v=vec![];for _ in 0..32{v.push(timed(||run(&mixed,&alternating,&expected)));}
    println!("{{\"kind\":\"alternating_long_lines\",\"queries\":256,\"median_us\":{:.3}}}",median_us(v));

    // A few queries around each edit/undo produce potentially poor cache
    // amortization. Exercise 8 and 24 qualifying long-column hits per cycle.
    for hits in [8usize,24] {
        let cycle_positions=positions.iter().copied().filter(|(a,_)|a.utf16_column>=512).take(hits).collect::<Vec<_>>();
        let mut d=Document::from(source.as_str());
        let mut v=vec![];
        for _ in 0..64 {
            v.push(timed(||{
                run(&d,&cycle_positions,&expected);
                d.replace_bytes(0..0,"z").unwrap();
                run(&d,&cycle_positions,&expected);
                assert!(d.undo());
            }));
        }
        assert_eq!(d.to_string(),source);
        println!("{{\"kind\":\"edit_undo_churn\",\"queries_per_epoch\":{hits},\"median_us\":{:.3}}}",median_us(v));
    }
}
