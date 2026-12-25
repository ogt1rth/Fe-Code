//! Big-endian u32 length + strict bounded UTF-8 JSON. The separate process is
//! a failure boundary; malformed or unsolicited messages revoke the session.
use super::{HostError, MAX_FRAME_BYTES, PROTOCOL_VERSION};
use serde_json::{Value, json};
use std::io::{self, Read, Write};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Operation {
    Hello,
    Activate,
    Execute,
    Deactivate,
}
impl Operation {
    pub(super) fn name(self)->&'static str {
        match self { Self::Hello=>"hello", Self::Activate=>"activate", Self::Execute=>"execute", Self::Deactivate=>"deactivate" }
    }
}
pub(super) fn request(session:u64,id:u32,op:Operation,payload:Value)->Value {
    json!({"version":PROTOCOL_VERSION,"session":session.to_string(),"id":id,"op":op.name(),"payload":payload})
}
pub(super) struct Reply {
    pub(super) ok:bool,
    pub(super) payload:Value,
}
pub(super) fn reply(value:Value,session:u64,id:u32)->Result<Reply,HostError>{
    let obj=value.as_object().ok_or(HostError::Protocol("Expected reply object"))?;
    if obj.len()!=5 || obj.get("version").and_then(Value::as_u64)!=Some(PROTOCOL_VERSION)
        || obj.get("session").and_then(Value::as_str)!=Some(session.to_string().as_str())
        || obj.get("id").and_then(Value::as_u64)!=Some(u64::from(id)) {
        return Err(HostError::Protocol("Wrong version, session, request ID or reply fields"));
    }
    let ok=obj.get("ok").and_then(Value::as_bool).ok_or(HostError::Protocol("Missing reply status"))?;
    let payload=obj.get("payload").filter(|v|v.is_object()).ok_or(HostError::Protocol("Missing reply payload"))?.clone();
    Ok(Reply{ok,payload})
}

pub(super) fn encode(value:&Value)->Result<Vec<u8>,HostError>{
    let mut bytes=serde_json::to_vec(value).map_err(|_|HostError::Protocol("Cannot serialize frame"))?;
    if bytes.is_empty() || bytes.len()>MAX_FRAME_BYTES {
        return Err(HostError::Protocol("Frame byte limit exceeded"));
    }
    let mut framed=Vec::with_capacity(bytes.len()+4);
    framed.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    framed.append(&mut bytes);
    Ok(framed)
}
pub(super) fn write_frame(output:&mut impl Write,value:&Value)->Result<(),HostError>{
    output.write_all(&encode(value)?)?;
    output.flush()?;
    Ok(())
}
pub(super) fn read_frame(input:&mut impl Read)->Result<Option<Value>,HostError>{
    let mut head=[0;4];
    loop {
        match input.read(&mut head[..1]) {
            Ok(0)=>return Ok(None),
            Ok(_)=>break,
            Err(e) if e.kind()==io::ErrorKind::Interrupted=>continue,
            Err(e)=>return Err(e.into()),
        }
    }
    input.read_exact(&mut head[1..])?;
    let length=u32::from_be_bytes(head) as usize;
    if length==0 || length>MAX_FRAME_BYTES {
        return Err(HostError::Protocol("Invalid frame length"));
    }
    let mut bytes=vec![0;length];
    input.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes).map(Some).map_err(|_|HostError::Protocol("Invalid framed JSON"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_frames_roundtrip_and_truncation_is_not_clean_eof(){
        let value=request(7,1,Operation::Hello,json!({}));
        let mut wire=Vec::new();
        write_frame(&mut wire,&value).unwrap();
        assert_eq!(read_frame(&mut wire.as_slice()).unwrap(),Some(value));
        assert!(matches!(read_frame(&mut &wire[..wire.len()-1]),Err(HostError::Io(_))));
        assert!(read_frame(&mut &[][..]).unwrap().is_none());
        let mut oversized=((MAX_FRAME_BYTES+1)as u32).to_be_bytes().to_vec();
        oversized.push(b'{');
        assert!(matches!(read_frame(&mut oversized.as_slice()),Err(HostError::Protocol(_))));
        assert!(matches!(encode(&json!({"x":"x".repeat(MAX_FRAME_BYTES)})),Err(HostError::Protocol(_))));
    }
    #[test]
    fn wrong_session_id_version_and_extra_fields_are_not_replies(){
        let good=json!({"version":1,"session":"5","id":3,"ok":true,"payload":{}});
        assert!(reply(good.clone(),5,3).is_ok());
        assert!(reply(good.clone(),6,3).is_err());
        assert!(reply(good.clone(),5,4).is_err());
        let mut wrong=good.clone();wrong["version"]=json!(2);
        assert!(reply(wrong,5,3).is_err());
        let mut extra=good;extra["op"]=json!("native.exec");
        assert!(reply(extra,5,3).is_err());
    }
}
