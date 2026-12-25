//! Approved isolated peer process driver. Same document and exact operation set
//! as the latency harness; holds labeled phases for an external RSS observer.
//! The only unsafe block calls Darwin's getrusage for the current process.
use fe_buffer::{Document, Position};
use std::hint::black_box;
use std::io::{Read, Write};

const INSERT: &str = "Δ🦀";
fn phase(name: &str) {
    assert!(cfg!(target_os = "macos"));
    let mut r: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: r is an initialized writable rusage of the C ABI's exact layout,
    // and RUSAGE_SELF reads only this benchmark process.
    assert_eq!(unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut r) }, 0);
    let user = r.ru_utime.tv_sec as u64 * 1_000_000 + r.ru_utime.tv_usec as u64;
    let sys = r.ru_stime.tv_sec as u64 * 1_000_000 + r.ru_stime.tv_usec as u64;
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "{{\"phase\":\"{name}\",\"pid\":{},\"user_us\":{user},\"system_us\":{sys},\"peak_rss_bytes_self\":{}}}",
        std::process::id(),
        r.ru_maxrss
    )
    .unwrap();
    out.flush().unwrap();
    let mut ack = [0];
    std::io::stdin().read_exact(&mut ack).unwrap();
    assert_eq!(ack, [b'\n']);
}
fn prefix(row: usize) -> String {
    format!("ROW_{row:06}_ λ🦀e\u{301} tail")
}
fn logical_lines(source: &str) -> Vec<&str> {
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
    lines
}
fn checked_build(source: &str, rows: usize) -> Document {
    let b = Document::from(black_box(source));
    assert_eq!(b.line_count(), rows);
    assert_eq!(b.to_string(), source);
    b
}
fn exercise(
    b: &mut Document,
    source: &str,
    lines: &[&str],
    rows: usize,
    picks: &[usize],
    ranges: &[(usize, usize)],
) {
    let texts = picks
        .iter()
        .map(|&row| b.line_text(row).unwrap())
        .collect::<Vec<_>>();
    for (got, &row) in texts.iter().zip(picks) {
        assert_eq!(got, lines[row]);
    }
    let long = rows / 4;
    let segments = ranges
        .iter()
        .map(|&(a, z)| {
            let bytes = b
                .position_range_to_bytes(
                    Position {
                        line: long,
                        utf16_column: a,
                    },
                    Position {
                        line: long,
                        utf16_column: z,
                    },
                )
                .unwrap();
            b.text_in_bytes(bytes).unwrap()
        })
        .collect::<Vec<_>>();
    let expected = " λ🦀".repeat(16);
    for segment in &segments {
        assert_eq!(segment, &expected);
    }
    let insert = |doc: &mut Document, row: usize| {
        let at = doc
            .position_to_byte(Position {
                line: row,
                utf16_column: 0,
            })
            .unwrap();
        doc.replace_bytes(at..at, INSERT).unwrap();
    };
    insert(b, picks[0]);
    assert_eq!(
        b.line_text(picks[0]).unwrap(),
        format!("{INSERT}{}", lines[picks[0]])
    );
    assert!(b.undo());
    for &row in &picks[..512] {
        insert(b, row);
        assert!(b.undo());
    }
    assert_eq!(b.to_string(), source);
    assert!(!b.is_dirty());
    black_box((&texts, &segments));
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    assert_eq!(args.len(), 2);
    let rows = args[1].parse::<usize>().unwrap();
    assert!([4000, 40000].contains(&rows));
    phase("baseline_engine_loaded");
    let source = std::fs::read_to_string(&args[0]).unwrap();
    assert!(source.len() <= 3 * 1024 * 1024);
    let lines = logical_lines(&source);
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
    phase("fixture_and_plan_loaded");
    // Keep same two full warmup passes as the peer latency harness, then
    // retain the final live model after its checked workload.
    for _ in 0..2 {
        let mut b = checked_build(&source, rows);
        exercise(&mut b, &source, &lines, rows, &picks, &ranges);
        black_box(b);
    }
    let mut b = checked_build(&source, rows);
    phase("warm_final_buffer_open");
    exercise(&mut b, &source, &lines, rows, &picks, &ranges);
    phase("retained_after_workload");
    black_box((&b, &source, &lines, &picks, &ranges));
    println!("{{\"done\":true,\"impl\":\"fe-document-rope\",\"rows\":{rows},\"source_bytes\":{},\"line_reads\":1024,\"range_reads\":256,\"edit_inverse_pairs\":512,\"warmups\":2,\"checks\":\"exact source, lines, ranges, insertion, undo snapshot\"}}",source.len());
}
