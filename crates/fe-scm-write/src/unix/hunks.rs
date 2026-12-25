use super::*;

pub(super) const MAX_TEXT_BYTES: usize = 1024 * 1024;
const MAX_HUNK_PREVIEW_BYTES: usize = 64 * 1024;
const MAX_HUNKS: usize = 1024;

pub(super) struct Generated {
    pub result: Vec<u8>,
    pub preview: String,
    pub count: usize,
}

/// libgit2's coordinates are one-based for nonempty ranges; an empty
/// old range names an insertion boundary (including zero before line 1).
fn byte_range(text: &[u8], start: u32, lines: u32) -> Result<std::ops::Range<usize>, Error> {
    let mut offsets = vec![0];
    offsets.extend(text.iter().enumerate().filter_map(|(i, &ch)| (ch == b'\n').then_some(i+1)));
    if offsets.last().copied() != Some(text.len()) { offsets.push(text.len()); }
    let start = if lines == 0 { start as usize } else {
        start.checked_sub(1).ok_or_else(|| unsupported("invalid hunk coordinates"))? as usize
    };
    let end = start.checked_add(lines as usize).ok_or_else(|| unsupported("invalid hunk coordinates"))?;
    let lo = *offsets.get(start).ok_or_else(|| unsupported("hunk starts outside text"))?;
    let hi = *offsets.get(end).ok_or_else(|| unsupported("hunk ends outside text"))?;
    Ok(lo..hi)
}

pub(super) fn generate(old: &[u8], new: &[u8], path: &Path, ordinal: usize, reverse:bool) -> Result<Generated, Error> {
    if old.len() > MAX_TEXT_BYTES || new.len() > MAX_TEXT_BYTES {
        return Err(unsupported("hunk text exceeds 1 MiB"));
    }
    if old.contains(&0) || new.contains(&0) || std::str::from_utf8(old).is_err() || std::str::from_utf8(new).is_err() {
        return Err(unsupported("hunk staging requires UTF-8 text without NUL bytes"));
    }
    let mut opts = git2::DiffOptions::new();
    opts.context_lines(3);
    let patch = git2::Patch::from_buffers(old, Some(path), new, Some(path), Some(&mut opts))?;
    let count = patch.num_hunks();
    if count > MAX_HUNKS || ordinal >= count {
        return Err(unsupported("selected hunk no longer exists or hunk count exceeds limit"));
    }
    let (hunk, nlines) = patch.hunk(ordinal)?;
    let old_range = byte_range(old, hunk.old_start(), hunk.old_lines())?;
    let new_range = byte_range(new, hunk.new_start(), hunk.new_lines())?;
    let mut preview = hunk.header().to_vec();
    for i in 0..nlines {
        let line = patch.line_in_hunk(ordinal, i)?;
        let origin = line.origin();
        let prefix = matches!(origin, '+' | '-' | ' ');
        if preview.len().saturating_add(line.content().len()).saturating_add(prefix as usize) > MAX_HUNK_PREVIEW_BYTES {
            return Err(unsupported("selected hunk preview exceeds 64 KiB"));
        }
        if prefix { preview.push(origin as u8); }
        preview.extend_from_slice(line.content());
    }
    let (base,source,replace,extract)=if reverse{(new,old,new_range,old_range)}
        else{(old,new,old_range,new_range)};
    let mut result=Vec::with_capacity(base.len()-replace.len()+extract.len());
    result.extend_from_slice(&base[..replace.start]);
    result.extend_from_slice(&source[extract]);
    result.extend_from_slice(&base[replace.end..]);
    if result == base { return Err(unsupported("selected hunk contains no byte changes")); }
    if result.len() > MAX_FILE_BYTES as usize { return Err(unsupported("staged blob exceeds action size limit")); }
    let preview = String::from_utf8(preview).map_err(|_| unsupported("hunk preview is not UTF-8"))?;
    Ok(Generated { result, preview, count })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_and_end_boundaries_no_final_newline_and_crlf_are_exact() {
        let path = Path::new("file.txt");
        for (before, after) in [
            (b"".as_slice(), b"before\n".as_slice()),
            (b"before\n", b""),
            (b"a\r\nb\r\n", b"a\r\nc\r\n"),
            (b"a\nb", b"a\nb\nc"),
            (b"a\nb\n", b"first\na\nb\n"),
        ] {
            let selected = generate(before,after,path,0,false).unwrap();
            assert_eq!(selected.count,1);
            assert_eq!(selected.result,after);
            let reversed=generate(before,after,path,0,true).unwrap();
            assert_eq!(reversed.result,before);
        }
    }
}
