use super::{anim::*,geometry::Geometry,shapes::Group,Animation,DEPTH,scene::{Picture,Effects,Coverage,Mode}};
use serde_json::Value as J;
use std::collections::HashMap;
use tiny_skia::*;

enum Content { Shapes(Group),Solid(Rect,Color),Comp(String,Option<Rect>),Null }
struct LayerMask {geometry:Geometry,opacity:Scalar,invert:bool,mode:Mode}
struct Layer {
    content:Content,tr:Xform,parent:Option<usize>,hidden:bool,
    ip:f32,op:f32,start:f32,stretch:f32,remap:Option<Scalar>,
    masks:Vec<LayerMask>,matte:i64,source:bool,
}
pub(super) struct Composition { layers:Vec<Layer>,pub bounds:Option<Rect> }
pub(super) fn bounds(j:&J,w:&str,h:&str)->Option<Rect>{Rect::from_xywh(0.,0.,num(&j[w],0.),num(&j[h],0.))}
fn solid_color(v:&J)->Color{
    let s=v.as_str().unwrap_or("").trim_start_matches('#');
    let n=if s.len()==6{u32::from_str_radix(s,16).unwrap_or(0)}else{0};
    Color::from_rgba8((n>>16) as u8,(n>>8) as u8,n as u8,255)
}
impl Composition{
    pub fn parse(j:&J)->Self{
        let arr=list(&j["layers"]);
        let indices:HashMap<_,_>=arr.iter().enumerate().filter_map(|(i,l)|Some((l["ind"].as_i64()?,i))).collect();
        let layers=arr.iter().enumerate().map(|(i,l)|{
            let content=match l["ty"].as_i64(){
                Some(4)=>Content::Shapes(Group::parse(&l["shapes"],0)),
                Some(1)=>bounds(l,"sw","sh").map_or(Content::Null,|r|Content::Solid(r,solid_color(&l["sc"]))),
                Some(0)=>Content::Comp(l["refId"].as_str().unwrap_or("").to_owned(),bounds(l,"w","h")),
                _=>Content::Null
            };
            let masks=list(&l["masksProperties"]).iter().filter_map(|m|{
                let mode=match m["mode"].as_str().unwrap_or("a"){"a"=>Mode::Add,"s"=>Mode::Subtract,"i"=>Mode::Intersect,_=>return None};
                Some(LayerMask{geometry:Geometry::bezier(&m["pt"]),opacity:Scalar::new(&m["o"],100.),invert:flag(&m["inv"]),mode})
            }).collect();
            Layer{content,tr:Xform::new(&l["ks"]),parent:l["parent"].as_i64().and_then(|n|indices.get(&n).copied()),
                hidden:flag(&l["hd"]),ip:num(&l["ip"],f32::NEG_INFINITY),op:num(&l["op"],f32::INFINITY),
                start:num(&l["st"],0.),stretch:num(&l["sr"],1.),remap:l.get("tm").map(|v|Scalar::new(v,0.)),masks,
                matte:l["tt"].as_i64().filter(|v|(1..=4).contains(v)).unwrap_or(0),
                source:flag(&l["td"]) || arr.get(i+1).and_then(|n|n["tt"].as_i64()).is_some_and(|n|(1..=4).contains(&n))}
        }).collect();Self{layers,bounds:bounds(j,"w","h")}
    }
    pub fn prepare<'a>(&'a self,anim:&'a Animation,ts:Transform,t:f32,ancestors:&mut Vec<&'a Composition>,budget:&mut usize)->Option<Picture>{
        if ancestors.len()>=DEPTH || ancestors.iter().any(|c|std::ptr::eq(*c,self)){return None}
        ancestors.push(self);
        let mut stack=Vec::new();
        for (i,l) in self.layers.iter().enumerate().rev(){
            if !l.source{if let Some(node)=self.layer(i,anim,ts,t,ancestors,0,budget){stack.push(node)}}
        }
        ancestors.pop();
        Picture::stack(stack)
    }
    fn layer<'a>(&'a self,i:usize,anim:&'a Animation,outer:Transform,t:f32,ancestors:&mut Vec<&'a Composition>,matte_depth:usize,budget:&mut usize)->Option<Picture>{
        if ancestors.len()+matte_depth>=DEPTH || *budget==0{return None} *budget-=1;
        let l=&self.layers[i];
        if l.hidden || t<l.ip || t>=l.op || matches!(l.content,Content::Null){return None}
        let opacity=(l.tr.opacity.at(t)*0.01).clamp(0.,1.);if opacity<=0.{return None}
        let mut ts=l.tr.matrix(t);let mut parent=l.parent;
        for _ in 0..DEPTH{
            let Some(p)=parent.and_then(|p|self.layers.get(p)) else{break};
            ts=p.tr.matrix(t).pre_concat(ts);parent=p.parent;
        }
        if parent.is_some(){return None}
        let ts=outer.pre_concat(ts);if !ts.is_finite() || ts.invert().is_none(){return None}
        let mut effects=Effects::default();
        let art=match &l.content{
            Content::Shapes(g)=>g.prepare(ts,t)?,
            Content::Solid(rect,color)=>{
                let mut paint=Paint::default();paint.set_color(*color);
                Picture::path(PathBuilder::from_rect(*rect),paint,FillRule::Winding,ts)?
            }
            Content::Comp(id,rect)=>{
                let child=anim.assets.get(id)?;
                let time=l.remap.as_ref().map_or_else(||(t-l.start)/if l.stretch==0.{1.}else{l.stretch},|tm|tm.at(t)*anim.fps);
                if let Some(r)=rect.or(child.bounds){effects.clip=Some(PathBuilder::from_rect(r).transform(ts)?)}
                child.prepare(anim,ts,time,ancestors,budget)?
            }
            Content::Null=>return None,
        };
        effects.masks=l.masks.iter().map(|m|Coverage{
            path:m.geometry.at(t).and_then(|p|p.as_ref().clone().transform(ts)),
            opacity:(m.opacity.at(t)*2.55).round().clamp(0.,255.) as u8,invert:m.invert,mode:m.mode
        }).collect();
        if l.matte!=0{
            let source=i.checked_sub(1).and_then(|p|self.layer(p,anim,outer,t,ancestors,matte_depth+1,budget));
            effects.matte=Some((source.map(Box::new),l.matte))
        }
        art.isolate(opacity,effects)
    }
}
