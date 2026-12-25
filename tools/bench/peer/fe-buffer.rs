//! Run against the exact frozen Fe Code buffer crate in an isolated scratch
//! Cargo example, no application or workspace. Comparable text-engine work
//! only: actual Document, same externally generated fixture/operations.
use fe_buffer::{Document, Position};
use std::{hint::black_box, time::Instant};
const INSERT: &str = "Δ🦀";
fn prefix(row: usize) -> String {
    format!("ROW_{row:06}_ λ🦀e\u{301} tail")
}
fn measure<T>(f: impl FnOnce() -> T) -> (f64, T) {
    let time = Instant::now();
    let v = f();
    (time.elapsed().as_secs_f64() * 1e6, v)
}
fn trial(
    source: &str,
    lines: &[&str],
    rows: usize,
    picks: &[usize],
    ranges: &[(usize, usize)],
) -> [f64; 4] {
    let (build_us, mut b) = measure(|| Document::from(black_box(source)));
    assert_eq!(b.line_count(), rows);
    assert_eq!(b.to_string(), source);
    let (line_us, texts) = measure(|| {
        picks
            .iter()
            .map(|&r| b.line_text(r).unwrap())
            .collect::<Vec<_>>()
    });
    for (got, &r) in texts.iter().zip(picks) {
        assert_eq!(got, lines[r]);
    }
    let long = rows / 4;
    let (range_us, segments) = measure(|| {
        ranges
            .iter()
            .map(|&(start, end)| {
                let a = b
                    .position_to_byte(Position {
                        line: long,
                        utf16_column: start,
                    })
                    .unwrap();
                let z = b
                    .position_to_byte(Position {
                        line: long,
                        utf16_column: end,
                    })
                    .unwrap();
                b.text_in_bytes(a..z).unwrap()
            })
            .collect::<Vec<_>>()
    });
    let expected = " λ🦀".repeat(16);
    for part in segments {
        assert_eq!(part, expected);
    }
    let edit = |b: &mut Document, row: usize| {
        let at = b
            .position_to_byte(Position {
                line: row,
                utf16_column: 0,
            })
            .unwrap();
        b.replace_bytes(at..at, INSERT).unwrap();
    };
    edit(&mut b, picks[0]);
    assert_eq!(
        b.line_text(picks[0]).unwrap(),
        format!("{INSERT}{}", lines[picks[0]])
    );
    assert!(b.undo());
    let (edit_inverse_us, ()) = measure(|| {
        for &row in &picks[..512] {
            edit(&mut b, row);
            assert!(b.undo());
        }
    });
    assert_eq!(b.to_string(), source);
    assert!(!b.is_dirty());
    [build_us, line_us, range_us, edit_inverse_us]
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    assert_eq!(args.len(), 2);
    let rows = args[1].parse::<usize>().unwrap();
    assert!([4000, 40000].contains(&rows));
    let source = std::fs::read_to_string(&args[0]).unwrap();
    assert!(source.len() <= 3 * 1024 * 1024);
    // Independent logical-line split with CRLF treated as one delimiter.
    let mut lines = Vec::new();
    let bytes = source.as_bytes();
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'\r' || bytes[at] == b'\n' {
            lines.push(&source[start..at]);
            if bytes[at] == b'\r' && bytes.get(at + 1) == Some(&b'\n') {
                at += 1;
            }
            start = at + 1;
        }
        at += 1;
    }
    lines.push(&source[start..]);
    assert_eq!(lines.len(), rows);
    let long = rows / 4;
    let picks = (0..1024)
        .map(|i| {
            let row = (i * 997 + 17) % rows;
            if row == long {
                row + 1
            } else {
                row
            }
        })
        .collect::<Vec<_>>();
    let ranges = (0..256)
        .map(|i| {
            let start = prefix(long).encode_utf16().count() + 4 * ((i * 997) % 8000);
            (start, start + 64)
        })
        .collect::<Vec<_>>();
    for _ in 0..2 {
        black_box(trial(&source, &lines, rows, &picks, &ranges));
    }
    let [build, line, range, edit] = trial(&source, &lines, rows, &picks, &ranges);
    println!("{{\"impl\":\"fe-document-rope\",\"rows\":{rows},\"source_bytes\":{},\"line_reads\":1024,\"range_reads\":256,\"edit_inverse_pairs\":512,\"warmups\":2,\"checks\":\"exact source, lines, ranges, insertion, undo snapshot\",\"build_us\":{build:.3},\"line_us\":{line:.3},\"range_us\":{range:.3},\"edit_inverse_us\":{edit:.3}}}",source.len());
}
