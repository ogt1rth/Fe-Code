//! Safe regex abstraction and explicitly optional native compatibility backend.
use std::ops::Range;

pub(crate) struct Match<'a>{
    text:&'a str,
    range:Range<usize>,
}
impl<'a> Match<'a>{
    pub fn start(&self)->usize{self.range.start}
    pub fn end(&self)->usize{self.range.end}
    pub fn as_str(&self)->&'a str{&self.text[self.range.clone()]}
}
pub(crate) struct Captures<'a>{
    text:&'a str,
    ranges:Vec<Option<Range<usize>>>,
}
impl<'a> Captures<'a>{
    pub fn get(&self,index:usize)->Option<Match<'a>>{
        Some(Match{text:self.text,range:self.ranges.get(index)?.clone()?})
    }
}
pub(crate) struct Regex{
    #[cfg(not(feature="native-onig"))]
    inner:fancy_regex::Regex,
    #[cfg(feature="native-onig")]
    inner:native::NativeRegex,
}
impl Regex{
    pub fn compile(pattern:&str)->Result<Self,String>{
        #[cfg(not(feature="native-onig"))]
        let inner=fancy_regex::RegexBuilder::new(pattern)
            .oniguruma_mode(true).multi_line(true).backtrack_limit(12_000)
            .delegate_size_limit(2<<20).delegate_dfa_size_limit(128<<10)
            .build().map_err(|e|e.to_string())?;
        #[cfg(feature="native-onig")]
        let inner=native::NativeRegex::compile(pattern)?;
        Ok(Self{inner})
    }
    pub fn find_from_pos<'a>(&self,text:&'a str,pos:usize)->Result<Option<Match<'a>>,String>{
        #[cfg(not(feature="native-onig"))]
        return self.inner.find_from_pos(text,pos).map(|value|value.map(|m|Match{text,range:m.start()..m.end()})).map_err(|e|e.to_string());
        #[cfg(feature="native-onig")]
        return Ok(self.captures_from_pos(text,pos)?.and_then(|c|c.get(0)));
    }
    pub fn captures_from_pos<'a>(&self,text:&'a str,pos:usize)->Result<Option<Captures<'a>>,String>{
        #[cfg(not(feature="native-onig"))]
        let ranges=self.inner.captures_from_pos(text,pos).map_err(|e|e.to_string())?
            .map(|c|(0..c.len()).map(|i|c.get(i).map(|m|m.start()..m.end())).collect());
        #[cfg(feature="native-onig")]
        let ranges=self.inner.search(text,pos)?;
        Ok(ranges.map(|ranges|Captures{text,ranges}))
    }
}

#[cfg(feature="native-onig")]
#[allow(unsafe_code)]
mod native{
    use std::{ffi::c_void, ops::Range, ptr::NonNull, sync::OnceLock};
    const MAX_CAPTURES:usize=1024;
    unsafe extern "C"{
        fn fe_onig_initialize()->i32;
        fn fe_onig_compile(pattern:*const u8,length:usize,error:*mut i32)->*mut c_void;
        fn fe_onig_free(regex:*mut c_void);
        fn fe_onig_search(regex:*mut c_void,text:*const u8,length:usize,position:usize,output:*mut i32,output_pairs:usize)->i32;
    }
    // These safe Rust methods own the C handle. Engine stays worker-local
    // (the handle is neither declared Send nor Sync). Match output bounds
    // and every UTF-8 boundary are checked before creating Rust ranges.
    pub(super) struct NativeRegex{handle:NonNull<c_void>}
    static INITIALIZED:OnceLock<Result<(),String>>=OnceLock::new();
    impl NativeRegex{
        pub(super) fn compile(pattern:&str)->Result<Self,String>{
            // SAFETY: process-wide Oniguruma initialization is serialized by
            // OnceLock. It receives only a local UTF-8 encoding list.
            INITIALIZED.get_or_init(||{
                let status=unsafe{fe_onig_initialize()};
                if status==0{Ok(())}else{Err(format!("Oniguruma initialization {status}"))}
            }).clone()?;
            if pattern.len()>32768{return Err("oversized regex".into());}
            let mut status=0;
            // SAFETY: the UTF-8 string is live for the invocation and passes
            // its exact length. The C adapter does not retain this buffer.
            let handle=unsafe{fe_onig_compile(pattern.as_ptr(),pattern.len(),&mut status)};
            Ok(Self{handle:NonNull::new(handle).ok_or_else(||format!("Oniguruma compile status {status}"))?})
        }
        pub(super) fn search(&self,text:&str,position:usize)->Result<Option<Vec<Option<Range<usize>>>>,String>{
            if text.len()>8193||!text.is_char_boundary(position){return Err("invalid regex input range".into());}
            let mut pairs=[-1i32;MAX_CAPTURES*2];
            // SAFETY: the handle remains owned throughout. Input points to a
            // live UTF-8 str; output pairs array has the advertised size.
            // C adapter checks bounds and owns/frees temporary search data.
            let count=unsafe{fe_onig_search(self.handle.as_ptr(),text.as_ptr(),text.len(),position,pairs.as_mut_ptr(),MAX_CAPTURES)};
            if count==-1{return Ok(None);}
            if count<=0||count as usize>MAX_CAPTURES{return Err(format!("Oniguruma bounded search status {count}"));}
            let mut captures=Vec::with_capacity(count as usize);
            for pair in pairs.chunks_exact(2).take(count as usize){
                if pair[0]==-1&&pair[1]==-1{captures.push(None);continue;}
                if pair[0]<0||pair[1]<pair[0]{return Err("invalid native match offsets".into());}
                let (start,end)=(pair[0] as usize,pair[1] as usize);
                if end>text.len()||!text.is_char_boundary(start)||!text.is_char_boundary(end){return Err("non-UTF-8 native offsets".into());}
                captures.push(Some(start..end));
            }
            Ok(Some(captures))
        }
    }
    impl Drop for NativeRegex{
        fn drop(&mut self){
            // SAFETY: this handle was returned by the adapter and is freed
            // exactly once. There is no concurrent use by other threads.
            unsafe{fe_onig_free(self.handle.as_ptr())}
        }
    }
}
