//! Explicit bounded HTTPS worker. The protected system curl executable is
//! a transport only; no shell, config file, proxy environment, credentials,
//! redirects followed by curl, or untrusted executable name.
use super::{Cancellation,Error,registry::{Transport,Response}};
use std::{io::Read,process::{Command,Stdio,Child},time::{Duration,Instant}};
use url::Url;
const MAX_HEADERS:usize=64*1024;
const DEADLINE_SECONDS:u64=45;
pub(crate) struct CurlTransport;
fn kill(child:&mut Child){let _=child.kill();let _=child.wait();}
fn parse(bytes:Vec<u8>,limit:usize)->Result<Response,Error>{
    let mut consumed=0usize;
    loop{
        let remain=bytes.get(consumed..).ok_or(Error::Network("missing HTTP headers"))?;
        let pos=remain.windows(4).position(|w|w==b"\r\n\r\n")
            .ok_or(Error::Network("missing HTTP header boundary"))?;
        let end=consumed+pos+4;
        if end>MAX_HEADERS{return Err(Error::Network("HTTP header limit"));}
        let raw=std::str::from_utf8(&bytes[consumed..end-4]).map_err(|_|Error::Network("HTTP header encoding"))?;
        let mut lines=raw.split("\r\n");
        let status_line=lines.next().ok_or(Error::Network("missing HTTP status"))?;
        let mut status_words=status_line.split_ascii_whitespace();
        if !status_words.next().is_some_and(|s|s.starts_with("HTTP/")){
            return Err(Error::Network("invalid HTTP status"));
        }
        let status=status_words.next().and_then(|s|s.parse::<u16>().ok()).filter(|n|(100..600).contains(n))
            .ok_or(Error::Network("invalid HTTP status code"))?;
        let mut location=None;
        for line in lines{
            let (k,v)=line.split_once(':').ok_or(Error::Network("invalid HTTP header"))?;
            let v=v.trim();
            if k.eq_ignore_ascii_case("location"){
                if location.replace(v.to_owned()).is_some(){return Err(Error::Network("duplicate redirect Location"));}
            }else if k.eq_ignore_ascii_case("content-encoding")&&!v.eq_ignore_ascii_case("identity"){
                return Err(Error::Network("unexpected compressed HTTP body"));
            }
        }
        consumed=end;
        if (100..200).contains(&status){continue;}
        let body=bytes.get(consumed..).ok_or(Error::Network("missing HTTP body"))?;
        if body.len()>limit{return Err(Error::Invalid("response byte limit"));}
        return Ok(Response{status,location,body:body.to_vec()});
    }
}
impl Transport for CurlTransport{
    fn get(&self,url:&Url,limit:usize,cancel:&Cancellation)->Result<Response,Error>{
        cancel.check()?;
        // Defence in depth: the registry validates exact artifact identities
        // before this transport can ever receive them.
        if url.scheme()!="https"||!matches!(url.host_str(),Some("open-vsx.org"|"openvsx.eclipsecontent.org"))
            ||url.port().is_some()||!url.username().is_empty()||url.password().is_some()||url.fragment().is_some(){
            return Err(Error::Invalid("HTTPS registry origin"));
        }
        #[cfg(not(unix))]
        {let _=(limit,url);return Err(Error::Unsupported("system HTTPS worker unavailable on this platform"));}
        #[cfg(unix)]
        {
            let cap=limit.checked_add(MAX_HEADERS).ok_or(Error::Invalid("HTTP byte limit"))?;
            let mut child=Command::new("/usr/bin/curl").env_clear()
                .args(["--disable","--silent","--show-error","--proto","=https","--proto-redir","=https",
                    "--max-time","40","--connect-timeout","8","--max-redirs","0","--noproxy","*",
                    "--max-filesize",&limit.to_string(),"--dump-header","-","--output","-",
                    "--request","GET","--header","Accept-Encoding: identity",
                    "--user-agent","Ferrous Code (Open VSX public API)","--url",url.as_str()])
                .stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped()).spawn()
                .map_err(|_|Error::Network("system curl unavailable"))?;
            let output=child.stdout.take().ok_or(Error::Network("missing curl output"))?;
            let reader=std::thread::spawn(move||{
                let mut out=Vec::new();
                output.take(cap as u64+1).read_to_end(&mut out)?;
                Ok::<_,std::io::Error>(out)
            });
            let start=Instant::now();
            let status=loop{
                if cancel.is_cancelled()||start.elapsed()>Duration::from_secs(DEADLINE_SECONDS){
                    kill(&mut child);let _=reader.join();
                    return Err(if cancel.is_cancelled(){Error::Cancelled}else{Error::Network("request deadline")});
                }
                match child.try_wait(){
                    Ok(Some(status))=>break status,
                    Ok(None)=>{
                        // A bounded reader may stop before curl has produced
                        // all bytes; closing the pipe makes curl terminate.
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(e)=>{kill(&mut child);let _=reader.join();return Err(e.into());}
                }
            };
            let bytes=reader.join().map_err(|_|Error::Network("response worker failed"))??;
            if bytes.len()>cap{return Err(Error::Invalid("response byte limit"));}
            if !status.success(){return Err(Error::Network("TLS, transport, timeout or transfer byte limit"));}
            parse(bytes,limit)
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn headers_and_body_are_separate_and_redirect_is_not_followed_by_parser(){
        let r=parse(b"HTTP/2 302 \r\nlocation: https://openvsx.eclipsecontent.org/p/n/1.2.3/p.n-1.2.3.vsix\r\n\r\nbody\r\n\r\nbytes".to_vec(),1024).unwrap();
        assert_eq!(r.status,302);
        assert_eq!(r.body,b"body\r\n\r\nbytes");
        assert!(r.location.unwrap().starts_with("https://openvsx.eclipsecontent.org/"));
        assert!(parse(b"HTTP/1.1 302 Redirect\r\nLocation: a\r\nLocation: b\r\n\r\n".to_vec(),10).is_err());
        assert!(parse(b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\nabc".to_vec(),10).is_err());
        assert!(parse(b"HTTP/1.1 200 OK\r\n\r\nabc".to_vec(),2).is_err());
    }
}
