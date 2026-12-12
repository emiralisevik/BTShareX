//! A CPU renderer for the vector-only 2D Lottie subset used in Telegram stickers.
mod anim;
mod geometry;
mod layers;
mod merge;
mod scene;
mod shapes;
mod style;
#[cfg(test)]
mod tests;

use image::RgbaImage;
use rayon::prelude::*;
use serde_json::Value;
use std::{collections::HashMap,fs::File,io::Read,path::Path};
use tiny_skia::{Pixmap,Transform,PathBuilder};
use layers::Composition;

const DEPTH:usize=48;
const MAX_INPUT:usize=32*1024*1024;

pub struct Animation {
    w:f32,h:f32,fps:f32,ip:f32,span:f32,
    root:Composition,assets:HashMap<String,Composition>,
}

fn read_limited(reader:impl Read)->Result<Vec<u8>,String>{
    let mut bytes=Vec::new();
    reader.take(MAX_INPUT as u64+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
    if bytes.len()>MAX_INPUT{return Err("Lottie input exceeds 32 MiB".into())}
    Ok(bytes)
}
impl Animation {
    pub fn from_json(data:&[u8])->Result<Animation,String>{
        if data.len()>MAX_INPUT{return Err("Lottie input exceeds 32 MiB".into())}
        let doc:Value=serde_json::from_slice(data).map_err(|e|format!("Invalid Lottie JSON: {e}"))?;
        if !doc["layers"].is_array(){return Err("Missing Lottie layers array".into())}
        let w=anim::num(&doc["w"],0.);let h=anim::num(&doc["h"],0.);let fps=anim::num(&doc["fr"],30.);
        if w<=0. || h<=0. || fps<=0.{return Err("Lottie dimensions and frame rate must be positive".into())}
        let ip=anim::num(&doc["ip"],0.);let span=(anim::num(&doc["op"],ip+1.)-ip).max(1.);
        let assets=anim::list(&doc["assets"]).iter().filter(|a|a["layers"].is_array()).filter_map(|a|Some((a["id"].as_str()?.to_owned(),Composition::parse(a)))).collect();
        Ok(Animation{w,h,fps,ip,span,assets,root:Composition::parse(&doc)})
    }
    pub fn from_tgs(data:&[u8])->Result<Animation,String>{
        let decoded=read_limited(flate2::read::GzDecoder::new(data))?;
        Self::from_json(&decoded)
    }
    pub fn load(path:&Path)->Result<Animation,String>{
        let data=read_limited(File::open(path).map_err(|e|format!("{}: {e}",path.display()))?)?;
        if data.starts_with(&[0x1f,0x8b]) {Self::from_tgs(&data)}else{Self::from_json(&data)}
    }
    pub fn width(&self)->f32{self.w}
    pub fn height(&self)->f32{self.h}
    pub fn fps(&self)->f32{self.fps}
    pub fn frame_count(&self)->u32{self.span.ceil() as u32}
    pub fn duration_s(&self)->f32{self.span/self.fps}

    /// Sample a zero-based, possibly fractional frame. The composition is
    /// centred in the output, with transparent letterboxing and straight RGBA.
    pub fn render(&self,frame:f32,w:u32,h:u32)->RgbaImage{
        if w==0 || h==0{return RgbaImage::new(w,h)}
        // The infallible API uses an empty image for impractical allocations.
        if u64::from(w)*u64::from(h)>32*1024*1024{return RgbaImage::default()}
        let scale=(w as f32/self.w).min(h as f32/self.h);
        let x=(w as f32-self.w*scale)*0.5;let y=(h as f32-self.h*scale)*0.5;
        let ts=Transform::from_translate(x,y).pre_scale(scale,scale);
        let t=self.ip+if frame.is_finite(){frame}else{0.};
        let mut scene=self.root.prepare(self,ts,t,&mut Vec::new(),&mut 100_000);
        if x>0.0001 || y>0.0001{
            if let Some(clip)=self.root.bounds.and_then(|r|PathBuilder::from_rect(r).transform(ts)){
                scene=scene.and_then(|s|s.isolate(1.,scene::Effects{clip:Some(clip),..Default::default()}))
            }
        }
        let render_band=|top:u32,rows:u32|{
            // Keep the scan converter's antialiased clip edge outside the
            // returned band. This also protects gradient strokes at tile joins.
            let first=top.saturating_sub(4);
            let last=(top+rows+4).min(h);
            let mut pix=Pixmap::new(w,last-first)?;
            if let Some(scene)=&scene{scene.render(&mut pix,0,first as i32)}
            let mut data=pix.take();
            if first!=top || last!=top+rows{
                let stride=w as usize*4;
                let offset=(top-first) as usize*stride;
                let len=rows as usize*stride;
                data.copy_within(offset..offset+len,0);data.truncate(len);
            }
            straighten(&mut data);
            Some(data)
        };
        let bands=if w as u64*h as u64>=128*1024{rayon::current_num_threads().min(8) as u32}else{1}.min(h);
        let data=if bands==1{render_band(0,h).unwrap_or_default()}else{
            let parts:Vec<_>=(0..bands).into_par_iter().map(|i|{
                let top=h*i/bands;render_band(top,h*(i+1)/bands-top).unwrap_or_default()
            }).collect();
            parts.concat()
        };
        RgbaImage::from_raw(w,h,data).unwrap_or_default()
    }
}
fn straighten(data:&mut [u8]){
        for p in data.chunks_exact_mut(4){
            let a=u32::from(p[3]);
            if a!=0 && a!=255 {
                for ch in &mut p[..3]{*ch=((u32::from(*ch)*255+a/2)/a).min(255) as u8}
            }
        }
}
