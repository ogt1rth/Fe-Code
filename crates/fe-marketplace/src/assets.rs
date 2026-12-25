//! Decoded, inert public extension presentation assets. No HTML execution,
//! remote embeds, script, external resource resolver, or generic URL API.
use crate::Error;
use std::io::Cursor;

pub(crate) const MAX_TEXT_BYTES:usize=512*1024;
pub(crate) const MAX_ICON_BYTES:usize=1024*1024;
const MAX_PNG_DIM:u32=512;
const MAX_OUTPUT_DIM:u32=256;
const MAX_CHUNKS:usize=256;

#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Asset<T>{
    NotAdvertised,
    Unavailable(String),
    Ready(T),
}

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct DecodedIcon{
    pub width:u32,
    pub height:u32,
    pub rgba:Vec<u8>,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct ReleaseAssets{
    pub readme:Asset<String>,
    pub changelog:Asset<String>,
    pub icon:Asset<DecodedIcon>,
}

pub(crate) fn text(bytes:Vec<u8>)->Result<String,Error>{
    if bytes.len()>MAX_TEXT_BYTES{return Err(Error::Invalid("extension text asset byte limit"));}
    let text=String::from_utf8(bytes).map_err(|_|Error::Invalid("extension text asset is not UTF-8"))?;
    // Plain text only. Keep ordinary RTL language, line breaks and tabs,
    // but do not allow invisibly reordered UI attribution or control data.
    Ok(text.replace("\r\n","\n").chars().map(|c|{
        if c=='\r'{'\n'}
        else if (c.is_control()&&c!='\n'&&c!='\t')||matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{206f}'){'�'}
        else{c}
    }).collect())
}

fn word(bytes:&[u8])->Result<u32,Error>{
    Ok(u32::from_be_bytes(bytes.try_into().map_err(|_|Error::Invalid("PNG field length"))?))
}

/// Preflight the complete PNG envelope before decode. Strip unneeded
/// ancillary data (including compressed text/ICC profiles) and reject
/// animation or unknown critical chunks. Keep only structural chunks and
/// transparency; all original chunk CRCs and exact end are validated.
fn sanitized_png(data:&[u8])->Result<Vec<u8>,Error>{
    let signature=b"\x89PNG\r\n\x1a\n";
    if data.len()>MAX_ICON_BYTES||data.get(..8)!=Some(signature){return Err(Error::Invalid("expected bounded PNG icon"));}
    let mut safe=signature.to_vec();let mut pos=8usize;let mut count=0;
    let mut header=false;let mut image=false;let mut end=false;let mut palette=false;let mut transparency=false;
    while pos<data.len(){
        count+=1;
        if count>MAX_CHUNKS{return Err(Error::Invalid("PNG chunk count limit"));}
        let length=word(data.get(pos..pos+4).ok_or(Error::Invalid("truncated PNG chunk"))?)? as usize;
        let stop=pos.checked_add(12).and_then(|n|n.checked_add(length)).ok_or(Error::Invalid("PNG chunk overflow"))?;
        let chunk=data.get(pos..stop).ok_or(Error::Invalid("truncated PNG chunk"))?;
        let kind=&chunk[4..8];let body=&chunk[8..8+length];let crc=word(&chunk[8+length..])?;
        if !kind.iter().all(u8::is_ascii_alphabetic)||crc32fast::hash(&chunk[4..8+length])!=crc{
            return Err(Error::Invalid("PNG icon chunk integrity"));
        }
        if !header&&kind!=b"IHDR"{return Err(Error::Invalid("PNG header order"));}
        let keep=match kind{
            b"IHDR"=>{
                if header||length!=13{return Err(Error::Invalid("PNG header"));}
                let width=word(&body[..4])?;let height=word(&body[4..8])?;
                if width==0||height==0||width>MAX_PNG_DIM||height>MAX_PNG_DIM{return Err(Error::Invalid("PNG icon dimensions"));}
                header=true;true
            }
            b"PLTE"=>{if palette||image{return Err(Error::Invalid("PNG palette order"));}palette=true;true}
            b"tRNS"=>{if transparency||image{return Err(Error::Invalid("PNG transparency order"));}transparency=true;true}
            b"IDAT"=>{image=true;true}
            b"IEND"=>{if !image||length!=0||stop!=data.len(){return Err(Error::Invalid("PNG final chunk"));}end=true;true}
            b"acTL"|b"fcTL"|b"fdAT"=>return Err(Error::Invalid("animated PNG icon unsupported")),
            _ if kind[0].is_ascii_uppercase()=>return Err(Error::Invalid("unsupported critical PNG chunk")),
            _=>false,
        };
        if keep{safe.extend_from_slice(chunk);}
        pos=stop;
    }
    if !header||!image||!end{return Err(Error::Invalid("incomplete PNG icon"));}
    Ok(safe)
}

pub(crate) fn icon(data:Vec<u8>)->Result<DecodedIcon,Error>{
    let sanitized=sanitized_png(&data)?;
    let mut reader=image::ImageReader::with_format(Cursor::new(sanitized),image::ImageFormat::Png);
    let mut limits=image::Limits::default();
    limits.max_image_width=Some(MAX_PNG_DIM);limits.max_image_height=Some(MAX_PNG_DIM);limits.max_alloc=Some(8*1024*1024);
    reader.limits(limits);
    let image=reader.decode().map_err(|_|Error::Invalid("PNG icon decode"))?.to_rgba8();
    let image=if image.width()>MAX_OUTPUT_DIM||image.height()>MAX_OUTPUT_DIM{
        let longest=image.width().max(image.height());
        let width=(image.width()*MAX_OUTPUT_DIM/longest).max(1);
        let height=(image.height()*MAX_OUTPUT_DIM/longest).max(1);
        image::imageops::thumbnail(&image,width,height)
    }else{image};
    let (width,height)=image.dimensions();
    let rgba=image.into_raw();
    if width==0||height==0||width>MAX_OUTPUT_DIM||height>MAX_OUTPUT_DIM||rgba.len()!=width as usize*height as usize*4{
        return Err(Error::Invalid("PNG decoded icon bounds"));
    }
    Ok(DecodedIcon{width,height,rgba})
}

#[cfg(test)]
mod tests{
    use super::*;
    fn png(w:u32,h:u32)->Vec<u8>{
        let rgba=image::RgbaImage::from_pixel(w,h,image::Rgba([34,170,85,255]));
        let mut bytes=Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(rgba).write_to(&mut bytes,image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }
    #[test]
    fn text_is_inert_and_png_decodes_under_dimensions_and_exact_chunk_bound(){
        assert_eq!(text("Hello\r\n<script>literal</script>\u{202e}\t".as_bytes().to_vec()).unwrap(),"Hello\n<script>literal</script>�\t");
        assert!(text(vec![0xff]).is_err());
        let icon=icon(png(2,3)).unwrap();
        assert_eq!((icon.width,icon.height,icon.rgba.len()),(2,3,24));
        assert_eq!(&icon.rgba[..4],&[34,170,85,255]);
        assert!(super::icon(png(513,1)).is_err());
        let resized=super::icon(png(512,256)).unwrap();
        assert_eq!((resized.width,resized.height),(256,128));
        let mut broken=png(1,1);broken.push(0);assert!(super::icon(broken).is_err());
        assert!(super::icon(b"<svg>not a PNG</svg>".to_vec()).is_err());
    }
}
