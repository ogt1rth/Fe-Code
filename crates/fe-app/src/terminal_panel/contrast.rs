//! Terminal display-only minimum contrast. Adapted from the exact pinned
//! xterm.js 6.1.0-beta.337 Color.ts algorithm and addon-webgl 0.20.0-beta.330
//! TextureAtlas.ts / CellColorResolver.ts. Copyright the xterm.js authors;
//! MIT licenses and pinned source details: assets/xterm-reference/NOTICE.md.
//! Raw ANSI/truecolor cells and theme tokens are never mutated.
use eframe::egui::Color32 as Color;
use std::sync::OnceLock;

const MIN_CONTRAST: f64 = 4.5;
const CACHE_SLOTS: usize = 4096;

fn rgb(c: Color) -> [u8; 3] {
    let [r,g,b,_]=c.to_srgba_unmultiplied();
    [r,g,b]
}
fn opaque(c: [u8; 3]) -> Color { Color::from_rgb(c[0],c[1],c[2]) }
fn luminance(c: [u8;3]) -> f64 {
    // Same WCAG transfer function and coefficients as the pinned source;
    // channels are integers, so compute its 256 possible values once.
    static CHANNEL: OnceLock<[f64;256]> = OnceLock::new();
    let table = CHANNEL.get_or_init(|| std::array::from_fn(|n| {
        let s=n as f64/255.;
        if s<=0.03928 { s/12.92 } else { ((s+0.055)/1.055).powf(2.4) }
    }));
    table[c[0] as usize]*0.2126+table[c[1] as usize]*0.7152+table[c[2] as usize]*0.0722
}
fn contrast(a:f64,b:f64)->f64 { (a.max(b)+0.05)/(a.min(b)+0.05) }
fn walk(bg:f64, mut fg:[u8;3], ratio:f64, increase:bool)->[u8;3] {
    let limit = if increase {255} else {0};
    while contrast(bg,luminance(fg))<ratio && fg != [limit;3] {
        // Source uses ceil(remaining * .1). Integer channel distances let
        // us express that exactly without three floating-point ceil calls.
        for channel in &mut fg {
            if increase { *channel += (255-*channel).div_ceil(10); }
            else { *channel -= channel.div_ceil(10); }
        }
    }
    fg
}
fn ensure(bg:[u8;3],fg:[u8;3],ratio:f64)->Option<[u8;3]> {
    let bl=luminance(bg);let fl=luminance(fg);
    if contrast(bl,fl)>=ratio { return None; }
    let increase=fl>=bl;
    let first=walk(bl,fg,ratio,increase);
    let first_ratio=contrast(bl,luminance(first));
    if first_ratio>=ratio { return Some(first); }
    let second=walk(bl,fg,ratio,!increase);
    if first_ratio>contrast(bl,luminance(second)) { Some(first) } else { Some(second) }
}
/// Actual xterm WebGL/DOM renderer exclusion. Box/block graphics and the
/// specified Powerline range visually serve as background colors.
pub(super) fn background_glyph(text:&str)->bool {
    text.chars().next().is_some_and(|c|matches!(c,'\u{2500}'..='\u{259F}'|'\u{E0A4}'..='\u{E0D6}'))
}
/// Opaque sRGB destination compositing, matching xterm's color.rgba.blend
/// for 8-bit opacity. Egui's linear blend is intentionally not substituted.
pub(super) fn blend(bg:Color,fg:Color,opacity:u8)->Color {
    let b=rgb(bg);let f=rgb(fg);let a=u16::from(opacity);
    opaque(std::array::from_fn(|i|((u16::from(f[i])*a+u16::from(b[i])*(255-a)+127)/255) as u8))
}
#[derive(Clone,Copy,PartialEq,Eq)]
struct Key { bg:[u8;3],fg:[u8;3],dim:bool }
impl Key {
    fn slot(self)->usize {
        let pack=|c:[u8;3]|u64::from(u32::from_be_bytes([0,c[0],c[1],c[2]]));
        let key=(pack(self.bg)<<24)|pack(self.fg)|(u64::from(self.dim)<<48);
        // A fixed-size direct-mapped cache with a full key comparison:
        // truecolor output can evict colors, but never overflow memory or
        // reuse a colliding color. Actual RGB keys naturally isolate themes.
        let mixed=key.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        (mixed>>(64-CACHE_SLOTS.trailing_zeros())) as usize
    }
}
#[derive(Clone,Copy)]
struct Entry { key:Key, value:Option<Color> }
#[derive(Default)]
pub(super) struct ContrastCache {
    slots: Vec<Option<Entry>>,
    #[cfg(test)] misses:usize,
}
impl ContrastCache {
    pub fn adjust(&mut self,bg:Color,fg:Color,dim:bool)->Option<Color> {
        let key=Key{bg:rgb(bg),fg:rgb(fg),dim};
        if self.slots.is_empty(){self.slots.resize(CACHE_SLOTS,None);}
        let slot=&mut self.slots[key.slot()];
        if let Some(entry)=slot { if entry.key==key { return entry.value; } }
        let value=ensure(key.bg,key.fg,if dim {MIN_CONTRAST/2.} else {MIN_CONTRAST}).map(opaque);
        *slot=Some(Entry{key,value});
        #[cfg(test)] { self.misses+=1; }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hex(text:&str)->[u8;3] {
        [u8::from_str_radix(&text[..2],16).unwrap(),u8::from_str_radix(&text[2..4],16).unwrap(),u8::from_str_radix(&text[4..],16).unwrap()]
    }
    #[test]
    fn exact_reference_vectors_extracted_from_pinned_xterm_color_ts() {
        // Independently executed the exact pure JS functions from the
        // integrity-verified upstream package to obtain these vectors.
        let cases=[
            ("191a1b","000000",4.5,Some("878787")),
            ("fafafd","ffffff",4.5,Some("6c6c6c")),
            ("191a1b","2472c8",4.5,Some("4e8ed3")),
            ("fafafd","949800",4.5,Some("6b6d00")),
            ("191a1b","cccccc",4.5,None),
            ("191a1b","000000",2.25,Some("595959")),
            ("333333","383838",4.5,Some("a2a2a2")),
            ("777777","888888",21.,Some("000000")),
            ("003399","445566",4.5,Some("a8afb7")),
            ("654321","664422",4.5,Some("c6b9ac")),
            ("000000","010101",4.5,Some("7a7a7a")),
            ("ffffff","fefefe",4.5,Some("6b6b6b")),
        ];
        for (bg,fg,ratio,answer) in cases {
            assert_eq!(ensure(hex(bg),hex(fg),ratio),answer.map(hex),"{bg} {fg} @ {ratio}");
        }
        for c in ["─","█","\u{E0A4}","\u{E0D6}"] {assert!(background_glyph(c));}
        for c in ["普通","A","\u{E0A3}","\u{E0D7}","\u{25A0}"] {assert!(!background_glyph(c));}
        assert_eq!(blend(opaque(hex("CD3131")),opaque(hex("1F323B")),128),opaque(hex("763236")));
        assert_eq!(blend(opaque(hex("191A1B")),opaque(hex("CCCCCC")),128),opaque(hex("737374")));
        assert_eq!(blend(Color::BLACK,opaque(hex("1F323B")),128),opaque(hex("10191E")));
    }
    #[test]
    fn cache_warms_both_ratios_and_remains_bounded_under_arbitrary_truecolor() {
        let mut cache=ContrastCache::default();
        let bg=opaque(hex("191a1b"));let fg=Color::BLACK;
        for _ in 0..1000 {assert_eq!(cache.adjust(bg,fg,false),Some(opaque(hex("878787"))));}
        assert_eq!(cache.misses,1);
        assert_eq!(cache.adjust(bg,fg,true),Some(opaque(hex("595959"))));
        for i in 0..20000u32 {let a=i.to_be_bytes();let fg=Color::from_rgb(a[1],a[2],a[3]);
            let expected=ensure(rgb(bg),rgb(fg),4.5).map(opaque);
            assert_eq!(cache.adjust(bg,fg,false),expected);
        }
        assert_eq!(cache.slots.len(),CACHE_SLOTS);
        assert!(std::mem::size_of::<Option<Entry>>()*CACHE_SLOTS<128*1024);
        assert_eq!(cache.adjust(bg,Color::BLACK,false),Some(opaque(hex("878787"))));
    }
    #[test]
    #[ignore="informational native color hot-path measurement; no machine-specific timing gate"]
    fn repeated_terminal_color_hot_path_measurement() {
        use std::{hint::black_box,time::Instant};
        let backgrounds=[Color::BLACK,opaque(hex("191a1b")),opaque(hex("fafafd"))];
        let foregrounds=[Color::BLACK,Color::WHITE,opaque(hex("2472c8")),opaque(hex("949800")),opaque(hex("CCCCCC"))];
        let cells:Vec<_>=(0..120*240).map(|i|(backgrounds[i%3],foregrounds[i%5],i%7==0)).collect();
        let start=Instant::now();
        for _ in 0..16 { for &(bg,fg,dim) in &cells {black_box(ensure(rgb(black_box(bg)),rgb(black_box(fg)),if dim{2.25}else{4.5}));} }
        let uncached=start.elapsed();
        let mut cache=ContrastCache::default();
        for &(bg,fg,dim) in &cells {black_box(cache.adjust(bg,fg,dim));}
        let warm=cache.misses;
        let start=Instant::now();
        for _ in 0..16 {for &(bg,fg,dim) in &cells {black_box(cache.adjust(black_box(bg),black_box(fg),dim));}}
        println!("{} cells: uncached {:?}, warmed {:?}; misses warm={} total={}",cells.len()*16,uncached,start.elapsed(),warm,cache.misses);
        assert!(cache.misses-warm<cells.len());
    }
}
