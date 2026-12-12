use super::anim::*;
use serde_json::Value as J;
use tiny_skia::*;

struct Gradient {
    count:usize, values:Track<Vec<f32>>,start:Pair,end:Pair, radial:bool,
    highlight:Scalar,angle:Scalar,static_stops:Option<Vec<GradientStop>>,
}
fn color(rgb:[f32;3],alpha:f32)->Color{
    let [r,g,b]=rgb.map(|c|c.clamp(0.,1.));
    Color::from_rgba(r,g,b,alpha.clamp(0.,1.)).unwrap_or(Color::TRANSPARENT)
}
fn sample<const N:usize>(stops:&[(f32,[f32;N])],at:f32,default:[f32;N])->[f32;N] {
    let n=stops.partition_point(|(p,_)|*p<=at);
    let Some((x,a))=n.checked_sub(1).and_then(|i|stops.get(i)) else{return stops.first().map_or(default,|(_,v)|*v)};
    let Some((y,b))=stops.get(n) else{return *a};
    let t=(at-x)/(y-x);
    std::array::from_fn(|i|a[i]+(b[i]-a[i])*t)
}
impl Gradient {
    fn new(j:&J)->Self{
        let count=j["g"]["p"].as_u64().unwrap_or(0).min(4096) as usize;
        let values=Track::new(&j["g"]["k"],Vec::new());
        let static_stops=values.fixed().map(|v|Self::stops(count,v));
        Self{count,values,static_stops,start:Pair::new(&j["s"],[0.;2]),end:Pair::new(&j["e"],[0.;2]),radial:j["t"]==2,
            highlight:Scalar::new(&j["h"],0.),angle:Scalar::new(&j["a"],0.)}
    }
    fn stops(count:usize,values:&[f32])->Vec<GradientStop>{
        let Some(data)=values.get(..count*4) else{return vec![]};
        let mut rgb:Vec<_>=data.chunks_exact(4).map(|p|(p[0].clamp(0.,1.),[p[1],p[2],p[3]])).collect();
        let mut alpha:Vec<_>=values[count*4..].chunks_exact(2).map(|p|(p[0].clamp(0.,1.),[p[1]])).collect();
        rgb.sort_by(|a,b|a.0.total_cmp(&b.0));alpha.sort_by(|a,b|a.0.total_cmp(&b.0));
        let mut stops=Vec::new();
        for &(at,c) in &rgb{stops.push((at,color(c,sample(&alpha,at,[1.])[0])))}
        for &(at,[a]) in &alpha{if rgb.binary_search_by(|p|p.0.total_cmp(&at)).is_err(){
            stops.push((at,color(sample(&rgb,at,[0.;3]),a)))
        }}
        stops.sort_by(|a,b|a.0.total_cmp(&b.0));
        stops.into_iter().map(|(p,c)|GradientStop::new(p,c)).collect()
    }
    fn shader(&self,t:f32)->Option<Shader<'static>>{
        let stops=self.static_stops.clone().unwrap_or_else(||Self::stops(self.count,&self.values.at(t)));
        let [x,y]=self.start.at(t);let [ex,ey]=self.end.at(t);let start=Point::from_xy(x,y);let end=Point::from_xy(ex,ey);
        if self.radial {
            let dx=ex-x;let dy=ey-y;let r=dx.hypot(dy);
            let angle=dy.atan2(dx)+self.angle.at(t).to_radians();
            let focus=r*(self.highlight.at(t)*0.01).clamp(-0.999,0.999);
            RadialGradient::new(Point::from_xy(x+focus*angle.cos(),y+focus*angle.sin()),start,r,stops,SpreadMode::Pad,Transform::identity())
        }else{LinearGradient::new(start,end,stops,SpreadMode::Pad,Transform::identity())}
    }
}
enum Brush { Flat(Track<[f32;3]>),Gradient(Box<Gradient>) }
struct Pen { width:Scalar,cap:LineCap,join:LineJoin,miter:Scalar,pattern:Vec<Scalar>,offset:Scalar }
pub(super) struct Style { brush:Brush, opacity:Scalar, rule:FillRule,pen:Option<Pen> }
impl Style {
    pub fn new(j:&J)->Self{
        let ty=j["ty"].as_str().unwrap_or("");
        let brush=if ty.starts_with('g'){Brush::Gradient(Box::new(Gradient::new(j)))}else{Brush::Flat(Track::new(&j["c"],[0.;3]))};
        let pen=if matches!(ty,"st"|"gs"){
            let mut pattern=Vec::new();let mut offset=Scalar::new(&J::Null,0.);
            for d in list(&j["d"]){match d["n"].as_str(){Some("d"|"g")=>pattern.push(Scalar::new(&d["v"],0.)),Some("o")=>offset=Scalar::new(&d["v"],0.),_=>{}}}
            Some(Pen{width:Scalar::new(&j["w"],1.),cap:match j["lc"].as_i64(){Some(2)=>LineCap::Round,Some(3)=>LineCap::Square,_=>LineCap::Butt},
                join:match j["lj"].as_i64(){Some(2)=>LineJoin::Round,Some(3)=>LineJoin::Bevel,_=>LineJoin::Miter},
                miter:Scalar::new(j.get("ml2").unwrap_or(&j["ml"]),4.),pattern,offset})
        }else{None};
        Self{brush,pen,rule:if j["r"]==2{FillRule::EvenOdd}else{FillRule::Winding},opacity:Scalar::new(&j["o"],100.)}
    }
    pub fn prepare(&self,path:&Path,ts:Transform,t:f32)->Option<super::scene::Picture>{
        let opacity=(self.opacity.at(t)*0.01).clamp(0.,1.);
        if opacity<=0. || !ts.is_finite() {return None}
        let mut paint=Paint::default();
        match &self.brush{
            Brush::Flat(c)=>paint.set_color(color(c.at(t),opacity)),
            Brush::Gradient(g)=>{let mut shader=g.shader(t)?;shader.apply_opacity(opacity);paint.shader=shader}
        }
        if let Some(pen)=&self.pen{
            let width=pen.width.at(t);if width<=0.{return None}
            let dash=if pen.pattern.is_empty(){None}else{
                let mut pattern:Vec<_>=pen.pattern.iter().map(|p|p.at(t).max(0.01)).collect();
                if pattern.len()%2!=0{pattern.extend_from_within(..)}
                StrokeDash::new(pattern,pen.offset.at(t))
            };
            let resolution=PathStroker::compute_resolution_scale(&ts);
            let dashed;
            let path=if let Some(dash)=dash{dashed=path.dash(&dash,resolution)?;&dashed}else{path};
            let outline=path.stroke(&Stroke{width,line_cap:pen.cap,line_join:pen.join,miter_limit:pen.miter.at(t).max(1.),dash:None},resolution)?;
            super::scene::Picture::path(outline,paint,FillRule::Winding,ts)
        }else{super::scene::Picture::path(path.clone(),paint,self.rule,ts)}
    }
}
