//! Native, inert Markdown subset for exact selected Open VSX presentation
//! text. No webview, HTML execution, external link clicks, embedded image
//! requests, or implicit extension installation. Parse once on the asset
//! worker; paint the resulting bounded native blocks in the detail editor.
use crate::theme_ui::PaintPalette;
use eframe::egui;

// Transitional bounded preview: the registry may supply a larger
// document, but native layout never processes that entire asset per frame.
const MAX_BLOCKS:usize=256;
const MAX_PREVIEW_BYTES:usize=48*1024;
const MAX_BLOCK_BYTES:usize=8*1024;
const MAX_INLINE_OPS:usize=128;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum InlineStyle { Plain, Strong, Code, Link, ImageAlt }
#[derive(Clone,Debug,PartialEq,Eq)]
struct Span { text:String, style:InlineStyle }
#[derive(Clone,Debug,PartialEq,Eq)]
enum Block {
    Heading(usize,Vec<Span>), Paragraph(Vec<Span>), Bullet(String,Vec<Span>),
    Quote(Vec<Span>), Code(String), Rule,
}
#[derive(Clone,Debug,Default,PartialEq,Eq)]
pub(super) struct MarkdownDoc { blocks:Vec<Block>, truncated:bool }

fn inline(text:&str)->Vec<Span>{
    let mut spans=Vec::new();let mut rest=text;
    for _ in 0..MAX_INLINE_OPS{
        if rest.is_empty(){return spans;}
        let next=["![","[","**","`"].into_iter().filter_map(|mark|rest.find(mark).map(|index|(index,mark)))
            .min_by_key(|(index,_)|*index);
        let Some((index,mark))=next else{break;};
        if index>0{spans.push(Span{text:rest[..index].into(),style:InlineStyle::Plain});}
        let tail=&rest[index+mark.len()..];
        let parsed=match mark{
            "**"|"`"=>tail.find(mark).map(|end|(&tail[..end],&tail[end+mark.len()..],
                if mark=="**"{InlineStyle::Strong}else{InlineStyle::Code})),
            "["|"!["=>tail.find("](").and_then(|end|{
                let dest=&tail[end+2..];
                let close=dest.find(')')?;
                // The destination is intentionally discarded. The only
                // rendered data is literal link label or image alt text.
                Some((&tail[..end],&dest[close+1..],if mark=="!["{InlineStyle::ImageAlt}else{InlineStyle::Link}))
            }),
            _=>None,
        };
        if let Some((label,remaining,style))=parsed{
            spans.push(Span{text:label.into(),style});rest=remaining;
        }else{
            // Malformed markup is displayed literally, with bounded work
            // instead of recursively rescanning unmatched delimiters.
            rest=&rest[index..];break;
        }
    }
    if !rest.is_empty(){spans.push(Span{text:rest.into(),style:InlineStyle::Plain});}
    spans
}
fn prefix(text:&str,max:usize)->&str{
    let mut n=text.len().min(max);
    while !text.is_char_boundary(n){n-=1;}
    &text[..n]
}
fn push(doc:&mut MarkdownDoc,block:Block){
    if doc.blocks.len()<MAX_BLOCKS{doc.blocks.push(block);}
    else{doc.truncated=true;}
}
fn flush_paragraph(doc:&mut MarkdownDoc,paragraph:&mut String){
    if !paragraph.is_empty(){push(doc,Block::Paragraph(inline(paragraph)));paragraph.clear();}
}
pub(super) fn parse(text:&str)->MarkdownDoc{
    let mut doc=MarkdownDoc::default();let mut paragraph=String::new();
    // Sanitize again at the native rendering boundary (including fixtures).
    // Clamp before and after replacement so expanded UTF-8 cannot inflate
    // per-frame work. Preserve line breaks, tabs and ordinary RTL text.
    let input=prefix(text,MAX_PREVIEW_BYTES);
    doc.truncated=input.len()!=text.len();
    let sanitized:String=input.chars().map(|c|{
        if (c.is_control()&&!matches!(c,'\n'|'\t'|'\r'))
            ||matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'){'�'}else{c}
    }).collect();
    let text=prefix(&sanitized,MAX_PREVIEW_BYTES);
    doc.truncated|=text.len()!=sanitized.len();
    let mut code:Option<(String,String)>=None;
    for original in text.lines(){
        if doc.blocks.len()>=MAX_BLOCKS{doc.truncated=true;break;}
        let line=prefix(original,MAX_BLOCK_BYTES);
        doc.truncated|=line.len()!=original.len();
        let trimmed=line.trim();
        if let Some((marker,body))=&mut code{
            if trimmed.starts_with(marker.as_str()){
                let (_,body)=code.take().expect("code block");
                push(&mut doc,Block::Code(body));
            }else{
                let room=MAX_BLOCK_BYTES.saturating_sub(body.len());
                if room>0{
                    let fragment=prefix(line,room.saturating_sub(1));
                    body.push_str(fragment);
                    body.push('\n');
                    doc.truncated|=fragment.len()!=line.len();
                }else{doc.truncated=true;}
            }
            continue;
        }
        if trimmed.starts_with("```")||trimmed.starts_with("~~~"){
            flush_paragraph(&mut doc,&mut paragraph);
            code=Some((trimmed[..3].into(),String::new()));continue;
        }
        if trimmed.is_empty(){flush_paragraph(&mut doc,&mut paragraph);continue;}
        let hashes=trimmed.bytes().take_while(|b|*b==b'#').count();
        let heading=(1..=6).contains(&hashes)&&trimmed.as_bytes().get(hashes)==Some(&b' ');
        if heading{
            flush_paragraph(&mut doc,&mut paragraph);
            push(&mut doc,Block::Heading(hashes,inline(trimmed[hashes+1..].trim_end_matches('#').trim())));
        }else if trimmed.len()>=3&&trimmed.bytes().all(|b|b==b'-'||b==b'*'||b==b'_'){
            flush_paragraph(&mut doc,&mut paragraph);push(&mut doc,Block::Rule);
        }else if let Some(body)=trimmed.strip_prefix("- ").or_else(||trimmed.strip_prefix("* ")).or_else(||trimmed.strip_prefix("+ ")){
            flush_paragraph(&mut doc,&mut paragraph);push(&mut doc,Block::Bullet("•".into(),inline(body)));
        }else if let Some((number,body))=trimmed.split_once(". ").filter(|(number,_)|!number.is_empty()&&number.len()<6&&number.bytes().all(|b|b.is_ascii_digit())){
            flush_paragraph(&mut doc,&mut paragraph);push(&mut doc,Block::Bullet(format!("{number}."),inline(body)));
        }else if let Some(body)=trimmed.strip_prefix("> "){
            flush_paragraph(&mut doc,&mut paragraph);push(&mut doc,Block::Quote(inline(body)));
        }else{
            if paragraph.len()+trimmed.len()+(if paragraph.is_empty(){0}else{1})>MAX_BLOCK_BYTES{
                flush_paragraph(&mut doc,&mut paragraph);
            }
            if !paragraph.is_empty(){paragraph.push(' ');}
            paragraph.push_str(trimmed);
        }
    }
    if let Some((_,body))=code{push(&mut doc,Block::Code(body));}
    flush_paragraph(&mut doc,&mut paragraph);
    doc
}
fn layout(spans:&[Span],paint:PaintPalette,size:f32)->egui::text::LayoutJob{
    let mut job=egui::text::LayoutJob::default();
    for span in spans{
        let (text,font,color)=match span.style{
            InlineStyle::Plain=>(span.text.clone(),egui::FontId::proportional(size),paint.editor_fg),
            InlineStyle::Strong=>(span.text.clone(),egui::FontId::proportional(size+0.5),paint.fg),
            InlineStyle::Code=>(span.text.clone(),egui::FontId::monospace(size),paint.editor_fg),
            InlineStyle::Link=>(span.text.clone(),egui::FontId::proportional(size),paint.link),
            InlineStyle::ImageAlt=>(format!("[Image: {}]",span.text),egui::FontId::proportional(size),paint.dim),
        };
        job.append(&text,0.,egui::TextFormat{font_id:font,color,..Default::default()});
    }
    job
}
pub(super) fn show(ui:&mut egui::Ui,paint:PaintPalette,doc:&MarkdownDoc){
    for (index,block) in doc.blocks.iter().enumerate(){
        ui.push_id(index,|ui|{
            match block{
                Block::Heading(level,spans)=>{
                    let size=match level{1=>26.,2=>22.,3=>18.,_=>15.};
                    ui.add_space(6.);
                    ui.add(egui::Label::new(layout(spans,paint,size)).wrap());
                }
                Block::Paragraph(spans)=>{
                    ui.add(egui::Label::new(layout(spans,paint,14.)).wrap());
                }
                Block::Bullet(marker,spans)=>{
                    ui.horizontal_top(|ui|{
                        ui.label(egui::RichText::new(marker).size(14.).color(paint.editor_fg));
                        ui.add(egui::Label::new(layout(spans,paint,14.)).wrap());
                    });
                }
                Block::Quote(spans)=>{
                    egui::Frame::none().inner_margin(egui::Margin::symmetric(12.,4.)).fill(paint.widget).show(ui,|ui|{
                        ui.add(egui::Label::new(layout(spans,paint,13.)).wrap());
                    });
                }
                Block::Code(code)=>{
                    egui::Frame::none().fill(paint.widget).rounding(4.).inner_margin(egui::Margin::same(8.)).show(ui,|ui|{
                        egui::ScrollArea::horizontal().id_salt(("code",index)).max_width(ui.available_width().max(1.)).show(ui,|ui|{
                            ui.add(egui::Label::new(egui::RichText::new(code).monospace().size(12.).color(paint.editor_fg)).extend());
                        });
                    });
                }
                Block::Rule=>{ui.separator();}
            }
            ui.add_space(7.);
        });
    }
    if doc.blocks.is_empty(){ui.weak("Document contains no previewable text.");}
    if doc.truncated{ui.weak("Document preview truncated at the safe display limit.");}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn markdown_formats_real_text_but_never_retains_link_or_image_destination(){
        let doc=parse("# Heading\n\n**Strong** [link](https://evil.example/) ![alt](https://evil.example/image.png)\n\n- Bullet\n\n```js\nconsole.log('literal')\n```\n<script>literal</script>");
        assert!(matches!(doc.blocks[0],Block::Heading(1,_)));
        let Block::Paragraph(spans)=&doc.blocks[1] else{panic!("paragraph")};
        assert!(spans.iter().any(|s|s.style==InlineStyle::Strong&&s.text=="Strong"));
        assert!(spans.iter().any(|s|s.style==InlineStyle::Link&&s.text=="link"));
        assert!(spans.iter().any(|s|s.style==InlineStyle::ImageAlt&&s.text=="alt"));
        assert!(!format!("{doc:?}").contains("evil.example"));
        assert!(doc.blocks.iter().any(|b|matches!(b,Block::Code(text) if text.contains("console.log"))));
        assert!(format!("{doc:?}").contains("<script>literal</script>"));
    }
    #[test]
    fn preview_strictly_bounds_utf8_blocks_and_long_fences(){
        let huge=format!("```text\n{}\n```\n# Afterwards","💡".repeat(MAX_PREVIEW_BYTES));
        let doc=parse(&huge);
        assert!(doc.truncated);
        assert!(doc.blocks.len()<=MAX_BLOCKS);
        assert!(doc.blocks.iter().any(|block|matches!(block,Block::Code(code) if code.len()<=MAX_BLOCK_BYTES)));
        let dense="# heading\nParagraph\n".repeat(MAX_BLOCKS+20);
        let doc=parse(&dense);
        assert_eq!(doc.blocks.len(),MAX_BLOCKS);
        assert!(doc.truncated);
        let literal=parse("Plain \u{202e} \u{001b}[31m");
        let Block::Paragraph(spans)=&literal.blocks[0] else{panic!("paragraph")};
        // The unmatched bracket introduces a separate literal span.
        // Assert the entire displayed stream, not a particular span split.
        assert!(spans.iter().all(|span| span.style==InlineStyle::Plain));
        let displayed=spans.iter().map(|span|span.text.as_str()).collect::<String>();
        assert_eq!(displayed,"Plain � �[31m");
    }

}
