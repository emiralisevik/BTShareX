use super::anim::*;
use serde_json::Value as J;
use std::sync::Arc;
use tiny_skia::{Path,PathBuilder,PathSegment,Point};

fn pt(x:f32,y:f32)->Point {Point::from_xy(x,y)}
fn lerp(a:Point,b:Point,t:f32)->Point {pt(a.x+(b.x-a.x)*t,a.y+(b.y-a.y)*t)}
#[derive(Clone,Copy,Default)]
struct Vertex { at:Point, inc:Point, out:Point }
impl Vertex {
    fn new(at:Point)->Self{Self{at,inc:at,out:at}}
}
#[derive(Clone,Default)]
struct Contour { vertices:Vec<Vertex>, closed:bool }
impl Sample for Contour {
    fn decode(j:&J)->Option<Self> {
        let j=list(j).first().unwrap_or(j);
        let vertices=j["v"].as_array()?.iter().enumerate().map(|(n,v)|{
            let [x,y]=<[f32;2]>::decode(v)?;
            let tangent=|k:&str| {let a=<[f32;2]>::decode(&j[k][n]).unwrap_or_default();pt(x+a[0],y+a[1])};
            Some(Vertex{at:pt(x,y),inc:tangent("i"),out:tangent("o")})
        }).collect::<Option<_>>()?;
        Some(Self{vertices,closed:flag(&j["c"])})
    }
    fn mix(&self,b:&Self,f:Fraction<'_,Self>)->Self {
        if self.vertices.len()!=b.vertices.len(){return self.clone()}
        let t=f.dim(0);
        Self{closed:self.closed,vertices:self.vertices.iter().zip(&b.vertices).map(|(a,b)|Vertex{
            at:lerp(a.at,b.at,t),inc:lerp(a.inc,b.inc,t),out:lerp(a.out,b.out,t)
        }).collect()}
    }
}
impl Contour {
    fn reverse(&mut self){
        if self.closed && !self.vertices.is_empty(){self.vertices[1..].reverse()} else {self.vertices.reverse()}
        for v in &mut self.vertices {std::mem::swap(&mut v.inc,&mut v.out)}
    }
    fn append(&self,b:&mut PathBuilder){
        let Some(first)=self.vertices.first() else{return};
        b.move_to(first.at.x,first.at.y);
        let mut prev=first;
        for v in self.vertices.iter().skip(1).chain(self.closed.then_some(first)){
            if prev.at==prev.out && v.inc==v.at {b.line_to(v.at.x,v.at.y)}
            else {b.cubic_to(prev.out.x,prev.out.y,v.inc.x,v.inc.y,v.at.x,v.at.y)}
            prev=v;
        }
        if self.closed {b.close()}
    }
    fn rounded(&self,r:f32)->Self {
        let n=self.vertices.len(); let mut vertices=Vec::new();
        for (i,v) in self.vertices.iter().enumerate(){
            if n<3 || (!self.closed && (i==0 || i+1==n)) || v.inc!=v.at || v.out!=v.at {vertices.push(*v);continue}
            let prev=self.vertices[(i+n-1)%n].at;let next=self.vertices[(i+1)%n].at;
            let mut a=Vertex::new(lerp(v.at,prev,(r/v.at.distance(prev).max(1e-8)).min(0.5)));
            let mut b=Vertex::new(lerp(v.at,next,(r/v.at.distance(next).max(1e-8)).min(0.5)));
            a.out=lerp(a.at,v.at,0.551915);b.inc=lerp(b.at,v.at,0.551915);
            vertices.extend([a,b]);
        }
        Self{vertices,closed:self.closed}
    }
}

enum Primitive {
    Bezier(Track<Contour>),
    Rect(Pair,Pair,Scalar),Ellipse(Pair,Pair),
    Star{pos:Pair,points:Scalar,rotation:Scalar,outer:Scalar,inner:Scalar,outer_round:Scalar,inner_round:Scalar,polygon:bool},
}
impl Primitive {
    fn fixed(&self)->bool {match self{
        Self::Bezier(b)=>b.fixed().is_some(),Self::Rect(p,s,r)=>p.fixed().is_some() && s.fixed().is_some() && r.fixed().is_some(),
        Self::Ellipse(p,s)=>p.fixed().is_some() && s.fixed().is_some(),
        Self::Star{pos,points,rotation,outer,inner,outer_round,inner_round,..}=> pos.fixed().is_some() && [points,rotation,outer,inner,outer_round,inner_round].iter().all(|p|p.fixed().is_some())
    }}
    fn contour(&self,t:f32)->Contour {
        match self {
            Self::Bezier(b)=>b.at(t),
            Self::Rect(p,s,r)=>{
                let [x,y]=p.at(t);let [w,h]=s.at(t).map(|n|n.abs()*0.5);
                let c=Contour{closed:true,vertices:[pt(x+w,y-h),pt(x+w,y+h),pt(x-w,y+h),pt(x-w,y-h)].map(Vertex::new).into()};
                let r=r.at(t).clamp(0.,w.min(h));
                if r==0. {return c}
                let mut c=c.rounded(r); c.vertices.rotate_left(1);c
            }
            Self::Ellipse(p,s)=>{
                let [x,y]=p.at(t);let [w,h]=s.at(t).map(|n|n.abs()*0.5);
                let k=0.551915;
                let vertices=[(0.,-h,k*w,0.),(w,0.,0.,k*h),(0.,h,-k*w,0.),(-w,0.,0.,-k*h)].map(|(dx,dy,tx,ty)|{
                    let at=pt(x+dx,y+dy);Vertex{at,inc:pt(at.x-tx,at.y-ty),out:pt(at.x+tx,at.y+ty)}
                }).into();
                Contour{closed:true,vertices}
            }
            Self::Star{pos,points,rotation,outer,inner,outer_round,inner_round,polygon}=>{
                let [x,y]=pos.at(t);let mult=if *polygon{1}else{2};
                let n=points.at(t).floor().clamp(2.,1024.) as usize*mult;
                let angle=(rotation.at(t)-90.).to_radians();
                let values=[(outer.at(t),outer_round.at(t)),(inner.at(t),inner_round.at(t))];
                let vertices=(0..n).map(|i|{
                    let (sin,cos)=(angle+std::f32::consts::TAU*i as f32/n as f32).sin_cos();
                    let (r,round)=values[i%mult];let at=pt(x+cos*r,y+sin*r);
                    let tangent=if *polygon {r*std::f32::consts::PI/n as f32*0.5} else {r*0.47829}*round*0.01;
                    Vertex{at,inc:pt(at.x+sin*tangent,at.y-cos*tangent),out:pt(at.x-sin*tangent,at.y+cos*tangent)}
                }).collect();Contour{closed:true,vertices}
            }
        }
    }
}
pub(super) struct Geometry { source:Option<Box<Primitive>>,fixed:Option<Arc<Path>>,rev:bool }
impl Geometry {
    fn new(source:Primitive,rev:bool)->Self {
        if source.fixed(){Self{fixed:Self::path(&source,rev,0.),source:None,rev}}
        else {Self{source:Some(Box::new(source)),fixed:None,rev}}
    }
    pub fn bezier(j:&J)->Self{Self::new(Primitive::Bezier(Track::new(j,Contour::default())),false)}
    pub fn shape(j:&J)->Option<Self>{
        let p=||Pair::new(&j["p"],[0.;2]);let s=||Pair::new(&j["s"],[0.;2]);let scalar=|k:&str|Scalar::new(&j[k],0.);
        let source=match j["ty"].as_str()?{
            "sh"=>Primitive::Bezier(Track::new(&j["ks"],Contour::default())),
            "el"=>Primitive::Ellipse(p(),s()),"rc"=>Primitive::Rect(p(),s(),scalar("r")),
            "sr"=>Primitive::Star{pos:p(),points:scalar("pt"),rotation:scalar("r"),outer:scalar("or"),inner:scalar("ir"),outer_round:scalar("os"),inner_round:scalar("is"),polygon:j["sy"]==2},
            _=>return None,
        };
        Some(Self::new(source,j["d"]==3))
    }
    fn path(source:&Primitive,rev:bool,t:f32)->Option<Arc<Path>>{
        let mut c=source.contour(t);if rev{c.reverse()}
        let mut b=PathBuilder::new();c.append(&mut b);b.finish().map(Arc::new)
    }
    pub fn at(&self,t:f32)->Option<Arc<Path>>{
        match &self.source {Some(s)=>Self::path(s,self.rev,t),None=>self.fixed.clone()}
    }
}

fn contours(path:&Path)->Vec<Contour>{
    let mut res=Vec::new();let mut c=Contour::default();
    for seg in path.segments(){
        match seg{
            PathSegment::MoveTo(p)=>{if !c.vertices.is_empty(){res.push(std::mem::take(&mut c))} c.vertices.push(Vertex::new(p))}
            PathSegment::LineTo(p)=>c.vertices.push(Vertex::new(p)),
            PathSegment::QuadTo(a,p)=>{if let Some(prev)=c.vertices.last_mut(){prev.out=lerp(prev.at,a,2./3.)}
                c.vertices.push(Vertex{at:p,inc:lerp(p,a,2./3.),out:p})}
            PathSegment::CubicTo(a,b,p)=>{if let Some(prev)=c.vertices.last_mut(){prev.out=a} c.vertices.push(Vertex{at:p,inc:b,out:p})}
            PathSegment::Close=>{c.closed=true;
                if c.vertices.len()>1 && c.vertices.first().map(|v|v.at)==c.vertices.last().map(|v|v.at){
                    if let Some(last)=c.vertices.pop(){c.vertices[0].inc=last.inc}
                }
            }
        }
    }
    if !c.vertices.is_empty(){res.push(c)} res
}
pub(super) fn round(path:&Path,r:f32)->Option<Path>{
    let mut b=PathBuilder::new();for c in contours(path){c.rounded(r).append(&mut b)} b.finish()
}

/// Flatten only for trims. Bound both deviation and length error near cusps.
fn flatten(points:&mut Vec<Point>,a:Point,b:Point,c:Point,d:Point,depth:u8){
    let chord=d-a;let len=chord.length();
    let deviation=((b-a).cross(chord)).abs().max(((c-a).cross(chord)).abs());
    if depth==9 || (deviation<=0.12*len && a.distance(b)+b.distance(c)+c.distance(d)<=len+0.12){points.push(d);return}
    let ab=lerp(a,b,0.5);let bc=lerp(b,c,0.5);let cd=lerp(c,d,0.5);
    let e=lerp(ab,bc,0.5);let f=lerp(bc,cd,0.5);let mid=lerp(e,f,0.5);
    flatten(points,a,ab,e,mid,depth+1);flatten(points,mid,f,cd,d,depth+1);
}
pub(super) struct Measured { contours:Vec<Vec<Point>>,pub length:f32 }
impl Measured {
    pub fn new(path:&Path)->Self {
        let mut lines=Vec::new();let mut length=0.;
        for c in contours(path){
            let Some(first)=c.vertices.first() else{continue};
            let mut points=vec![first.at];let mut prev=first;
            for v in c.vertices.iter().skip(1).chain(c.closed.then_some(first)){
                flatten(&mut points,prev.at,prev.out,v.inc,v.at,0);prev=v;
            }
            length+=points.windows(2).map(|w|w[0].distance(w[1])).sum::<f32>();lines.push(points)
        }
        Self{contours:lines,length}
    }
    pub fn section(&self,b:&mut PathBuilder,start:f32,end:f32){
        let mut at=0.;
        for contour in &self.contours{
            let mut first=true;
            for p in contour.windows(2){
                let len=p[0].distance(p[1]);let next=at+len;
                if at>=end{return}
                if next>start && len>0. {
                    if first{let a=lerp(p[0],p[1],((start-at)/len).max(0.));b.move_to(a.x,a.y);first=false}
                    let z=lerp(p[0],p[1],((end-at)/len).min(1.));b.line_to(z.x,z.y)
                }
                at=next;
            }
        }
    }
}
