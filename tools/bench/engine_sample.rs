//! Read-only operation microbench on an explicitly selected generated v1 fixture.
//! Prints raw timings in µs. These are not GPU, UI latency, or competitor results.
mod headless_contract;
use fe_buffer::Document;
use fe_workspace::Workspace;
use std::{
    error::Error,
    io,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Instant,
};

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}
fn measure<T>(f: impl FnOnce() -> T) -> (u128, T) {
    let t = Instant::now();
    let v = f();
    (t.elapsed().as_micros(), v)
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args
        .first()
        .is_some_and(|x| x == "--headless-contract" || x == "--headless-render-contract")
    {
        let n = match args.get(1) {
            None => 1,
            Some(v) => v
                .to_str()
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|n| (1..=5).contains(n))
                .ok_or_else(|| invalid("sample count must be 1..=5"))?,
        };
        if args.len() > 2 {
            return Err(invalid(
                "usage: engine-sample --headless-contract|--headless-render-contract [samples]",
            )
            .into());
        }
        if args[0] == "--headless-render-contract" {
            headless_contract::run_paint(n);
        } else {
            headless_contract::run(n);
        }
        return Ok(());
    }
    if args.len() != 1 {
        return Err(invalid(
            "usage: engine-sample PATH_TO_GENERATED_V1_FIXTURE | --headless-contract [samples] | --headless-render-contract [samples]",
        )
        .into());
    }
    let ws = Workspace::open(Path::new(&args[0]))?;
    let initial = ws.read_text("start.txt")?;
    if !initial.starts_with("Fe Code benchmark v1\n") || initial.lines().count() != 1025 {
        return Err(invalid("unexpected fixture").into());
    }
    let mut expected: Vec<_> = (0..8)
        .map(|g| PathBuf::from(format!("notes/group_{g}/note_15.txt")))
        .collect();
    expected.sort();
    let stop = AtomicBool::new(false);
    // One untimed, correctness-checked warmup followed by nine measured samples.
    println!("sample,workspace_literal_search_us,open_file_to_document_us,rope_1024_insert_undo_pairs_us");
    for round in 0..10 {
        let (search, r) = measure(|| ws.search_text("fe_bench_unique_needle", 128, &stop));
        let r = r?;
        let mut found: Vec<_> = r.items.iter().map(|m| m.path.clone()).collect();
        found.sort();
        if r.truncated
            || r.cancelled
            || r.skipped != 0
            || found != expected
            || r.items.iter().any(|m| m.line != 32)
        {
            return Err(invalid("fixture search mismatch").into());
        }
        let (load, doc) = measure(|| ws.read_text("start.txt").map(Document::from));
        let doc = doc?;
        if doc.len_bytes() != initial.len() {
            return Err(invalid("open bytes mismatch").into());
        }
        let source = initial.repeat(48);
        let mut big = Document::from(source.as_str());
        let (edits, result) = measure(|| -> Result<(), Box<dyn Error>> {
            for n in 0..1024 {
                let row = 1 + ((n * 997) % 49000);
                let pos = big
                    .line_start_byte(row)
                    .ok_or_else(|| invalid("missing fixture line"))?;
                big.replace_bytes(pos..pos, "Δ")?;
                if !big.undo() {
                    return Err(invalid("undo failed").into());
                }
            }
            Ok(())
        });
        result?;
        if big.to_string() != source || big.is_dirty() {
            return Err(invalid("undo didn't restore original bytes and saved revision").into());
        }
        if round > 0 {
            println!("{round},{search},{load},{edits}")
        }
    }
    Ok(())
}
