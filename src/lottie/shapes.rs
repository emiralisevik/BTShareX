use super::scene::{Picture,Effects};
use super::{anim::*,geometry::{Geometry,Measured,round},style::Style};
use serde_json::Value as J;
use std::{ops::Range,sync::Arc};
use tiny_skia::*;

enum Item{
    Shape(Geometry), Style(Box<Style>), Group(Group),
    Trim{start:Scalar,end:Scalar,offset:Scalar,sequential:bool}, Round(Scalar),Merge,
    Repeat{items:Vec<Item>,copies:Scalar,offset:Scalar,tr:Box<Xform>,start:Scalar,end:Scalar,below:bool},
}
pub(super) struct Group { items:Vec<Item>,tr:Option<Box<Xform>> }
impl Group {
    pub fn parse(j:&J,depth:usize)->Self{
        let mut items=Vec::new();let mut tr=None;let mut repeat_depth=depth;
        if depth<super::DEPTH{
            for v in list(j).iter().filter(|v|!flag(&v["hd"])){
                let scalar=|k:&str,d:f32|Scalar::new(&v[k],d);
                let item=match v["ty"].as_str(){
                    Some("sh"|"rc"|"el"|"sr")=>Geometry::shape(v).map(Item::Shape),
                    Some("fl"|"st"|"gf"|"gs")=>Some(Item::Style(Box::new(Style::new(v)))),
                    Some("gr")=>Some(Item::Group(Self::parse(&v["it"],depth+1))),
                    Some("tr")=>{tr=Some(Box::new(Xform::new(v)));None}
                    Some("rd")=>Some(Item::Round(scalar("r",0.))),
                    Some("mm")=>Some(Item::Merge),
                    Some("tm")=>Some(Item::Trim{start:scalar("s",0.),end:scalar("e",100.),offset:scalar("o",0.),sequential:v["m"]==2}),
                    Some("rp")=>{
                        // A repeater consumes the preceding artwork, including its paints.
                        // Limit nesting here too: sibling repeaters build an implicit tree.
                        repeat_depth+=1;if repeat_depth>=super::DEPTH{continue}
                        Some(Item::Repeat{items:std::mem::take(&mut items),copies:scalar("c",1.),offset:scalar("o",0.),tr:Box::new(Xform::new(&v["tr"])),
                            start:Scalar::new(&v["tr"]["so"],100.),end:Scalar::new(&v["tr"]["eo"],100.),below:v["m"]==2})
                    }
                    _=>None,
                };
                if let Some(item)=item{items.push(item)}
            }
        }
        Self{items,tr}
    }
    pub fn prepare(&self,ts:Transform,t:f32)->Option<Picture>{
        let mut frame=Frame{paths:Vec::new(),t,budget:100_000};
        let ops=frame.group(self,Transform::identity(),1.,0);
        frame.picture(&ops,ts)
    }
}

// Each style references a range of geometry. Later modifiers can update that
// geometry even when the style appears before the modifier in the JSON.
struct Leaf {path:Option<Arc<Path>>,ts:Transform}
impl Leaf{
    fn in_space(&self,space:Transform)->Option<Arc<Path>>{
        let path=self.path.as_ref()?;
        if self.ts==space {return Some(path.clone())}
        let relative=space.invert()?.pre_concat(self.ts);
        path.as_ref().clone().transform(relative).map(Arc::new)
    }
}
enum Draw<'a>{Style(&'a Style,Range<usize>,Transform),Group(Vec<Draw<'a>>,f32)}
struct Frame {paths:Vec<Leaf>,t:f32,budget:usize}
impl Frame {
    fn group<'a>(&mut self,g:&'a Group,ts:Transform,opacity:f32,depth:usize)->Draw<'a>{
        let (ts,alpha)=g.tr.as_ref().map_or((ts,opacity),|tr|(ts.pre_concat(tr.matrix(self.t)),opacity*tr.opacity.at(self.t)*0.01));
        self.items(&g.items,ts,alpha.clamp(0.,1.),depth)
    }
    fn items<'a>(&mut self,items:&'a [Item],ts:Transform,opacity:f32,depth:usize)->Draw<'a>{
        let mut ops=Vec::new();
        if depth>=super::DEPTH || opacity<=0. || !ts.is_finite(){return Draw::Group(ops,0.)}
        let first=self.paths.len();let t=self.t;
        for item in items{
            if self.budget==0{break}self.budget-=1;
            match item{
                Item::Shape(g)=>self.paths.push(Leaf{path:g.at(t),ts}),
                Item::Style(s)=>ops.push(Draw::Style(s,first..self.paths.len(),ts)),
                Item::Group(g)=>ops.push(self.group(g,ts,1.,depth+1)),
                Item::Merge=>{
                    let leaves=&mut self.paths[first..];
                    let paths=leaves.iter().filter_map(|leaf|leaf.in_space(ts)).collect::<Vec<_>>();
                    let merged=super::merge::union(&paths);
                    for leaf in leaves.iter_mut(){leaf.path=None}
                    if let Some(leaf)=leaves.first_mut(){*leaf=Leaf{path:merged,ts}}
                }
                Item::Round(r)=>{let r=r.at(t);if r>0.{for leaf in &mut self.paths[first..]{
                    leaf.path=leaf.in_space(ts).and_then(|p|round(&p,r)).map(Arc::new);leaf.ts=ts
                }}}
                Item::Trim{start,end,offset,sequential}=>Self::trim(&mut self.paths[first..],ts,start.at(t)*0.01,end.at(t)*0.01,offset.at(t)/360.,*sequential),
                Item::Repeat{items,copies,offset,tr,start,end,below}=>{
                    let copies=copies.at(t).ceil().clamp(0.,512.) as usize;
                    let (a,b)=(start.at(t)*0.01,end.at(t)*0.01);
                    for j in 0..copies{
                        if self.budget==0{break}self.budget-=1;
                        let i=if *below{j}else{copies-1-j};
                        let f=i as f32/copies.saturating_sub(1).max(1) as f32;
                        ops.push(self.items(items,ts.pre_concat(tr.repeated(t,i as f32+offset.at(t))),(a+(b-a)*f).clamp(0.,1.),depth+1))
                    }
                }
            }
        }
        Draw::Group(ops,opacity)
    }
    fn trim(leaves:&mut [Leaf],ts:Transform,start:f32,end:f32,offset:f32,sequential:bool){
        let span=(end-start).abs();if span>=0.999999{return}
        if span<0.000001{for leaf in leaves{leaf.path=None}return}
        let start=(start.min(end)+offset).rem_euclid(1.);let end=start+span;
        let measures:Vec<_>=leaves.iter().map(|leaf|leaf.in_space(ts).map(|p|Measured::new(&p))).collect();
        let total:f32=measures.iter().flatten().map(|m|m.length).sum();
        let mut before=0.;
        // Individual mode traverses paths in document order with one shared length.
        for (leaf,measure) in leaves.iter_mut().zip(measures){
            let Some(m)=measure else {continue};
            let (length,base)=if sequential{(total,before)}else{(m.length,0.)};
            before+=m.length;
            let mut b=PathBuilder::new();
            m.section(&mut b,start*length-base,end.min(1.)*length-base);
            if end>1.{m.section(&mut b,-base,(end-1.)*length-base)}
            leaf.path=b.finish().map(Arc::new);leaf.ts=ts;
        }
    }
    fn picture(&self,op:&Draw<'_>,outer:Transform)->Option<Picture>{
        match op{
            Draw::Style(style,range,ts)=>{
                let leaves=&self.paths[range.clone()];
                let path=if let [leaf]=leaves{leaf.in_space(*ts)?}else{
                    let mut b=PathBuilder::new();
                    for leaf in leaves{if let Some(p)=leaf.in_space(*ts){b.push_path(&p)}}
                    Arc::new(b.finish()?)
                };
                style.prepare(&path,outer.pre_concat(*ts),self.t)
            }
            Draw::Group(ops,alpha)=>{
                let children=ops.iter().rev().filter_map(|op|self.picture(op,outer)).collect();
                Picture::stack(children)?.isolate(*alpha,Effects::default())
            }
        }
    }
}
