//! Decode property tracks once. Sampling is immutable and uses binary search.
use serde_json::Value as J;
use tiny_skia::Transform;

pub(super) fn num(j: &J, default: f32) -> f32 {
    j.as_f64().map(|n| n as f32).filter(|n| n.is_finite() && n.abs() <= 1e12).unwrap_or(default)
}
pub(super) fn list(j: &J) -> &[J] { j.as_array().map(Vec::as_slice).unwrap_or_default() }
pub(super) fn flag(j: &J) -> bool { j.as_bool().unwrap_or_else(|| j.as_i64() == Some(1)) }

#[derive(Clone, Copy)]
struct Ease { x1:f32, y1:f32, x2:f32, y2:f32 }
fn cubic(t:f32, a:f32,b:f32,c:f32,d:f32) -> f32 {
    let s=1.-t;
    s*s*s*a + 3.*s*t*(s*b+t*c) + t*t*t*d
}
impl Ease {
    fn at(self,x:f32)->f32 {
        if x==0. || x==1. || (self.x1==self.y1 && self.x2==self.y2) {return x}
        let mut u=x;
        let (mut lo,mut hi)=(0.,1.);
        for i in 0..28 {
            let err=cubic(u,0.,self.x1,self.x2,1.)-x;
            if err.abs()<1e-7 {break}
            if err>0. {hi=u} else {lo=u}
            let s=1.-u;
            let slope=3.*(s*s*self.x1+2.*s*u*(self.x2-self.x1)+u*u*(1.-self.x2));
            let candidate=u-err/slope;
            u=if i<6 && candidate>lo && candidate<hi {candidate} else {(lo+hi)*0.5};
        }
        cubic(u,0.,self.y1,self.y2,1.)
    }
}
fn component(j:&J,i:usize,default:f32)->f32 {
    let v=j.as_array().and_then(|a| a.get(i).or_else(||a.first())).unwrap_or(j);
    num(v,default)
}
struct Key<T> {
    time:f32, start:T, end:Option<T>, ease:Vec<Ease>, hold:bool,
    tangents:Option<([f32;2],[f32;2])>,
    distances:Option<Box<[f32;33]>>,
}
pub(super) struct Fraction<'a,T> { key:&'a Key<T>, t:f32 }
impl<T> Fraction<'_,T> {
    pub fn dim(&self,i:usize)->f32 {
        self.key.ease.get(i).or_else(||self.key.ease.first()).map_or(self.t,|e|e.at(self.t))
    }
}
pub(super) trait Sample:Clone {
    fn decode(j:&J)->Option<Self>;
    fn mix(&self,other:&Self,f:Fraction<'_,Self>)->Self;
    fn xy(&self)->Option<[f32;2]>{None}
}
pub(super) struct Track<T> { base:T, keys:Vec<Key<T>> }
impl<T:Sample> Track<T> {
    pub fn new(prop:&J,default:T)->Self {
        let j=prop.get("k").unwrap_or(prop);
        let mut keys:Vec<Key<T>>=Vec::new();
        if list(j).first().is_some_and(|k|k.get("t").is_some()) {
            for k in list(j) {
                let prev=keys.last();
                let start=T::decode(&k["s"]).or_else(||prev.map(|p|p.end.as_ref().unwrap_or(&p.start).clone())).unwrap_or_else(||default.clone());
                let count=["i","o"].iter().flat_map(|k1|["x","y"].map(|k2|list(&k[*k1][k2]).len())).max().unwrap_or(1).clamp(1,64);
                let ease=if k["o"].is_object() && k["i"].is_object() {(0..count).map(|d| Ease{
                    x1:component(&k["o"]["x"],d,0.).clamp(0.,1.), y1:component(&k["o"]["y"],d,0.),
                    x2:component(&k["i"]["x"],d,1.).clamp(0.,1.), y2:component(&k["i"]["y"],d,1.)
                }).collect()} else {Vec::new()};
                keys.push(Key{time:num(&k["t"],0.),start,end:T::decode(&k["e"]),ease,hold:flag(&k["h"]),
                    tangents:<[f32;2]>::decode(&k["to"]).zip(<[f32;2]>::decode(&k["ti"])),distances:None});
            }
            keys.sort_by(|a,b|a.time.total_cmp(&b.time));
            for i in 0..keys.len().saturating_sub(1){
                let key=&keys[i];
                let Some((out,inc))=key.tangents else{continue};
                let (Some(a),Some(b))=(key.start.xy(),key.end.as_ref().unwrap_or(&keys[i+1].start).xy()) else{continue};
                let mut distances=Box::new([0.;33]);let mut prev=a;
                for n in 1..=32{
                    let p:[f32;2]=std::array::from_fn(|d|cubic(n as f32/32.,a[d],a[d]+out[d],b[d]+inc[d],b[d]));
                    distances[n]=distances[n-1]+(p[0]-prev[0]).hypot(p[1]-prev[1]);prev=p;
                }
                keys[i].distances=Some(distances);
            }
            Self{base:default,keys}
        } else {Self{base:T::decode(j).unwrap_or(default),keys}}
    }
    pub fn fixed(&self)->Option<&T> {self.keys.is_empty().then_some(&self.base)}
    pub fn at(&self,t:f32)->T {
        if self.keys.is_empty(){return self.base.clone()}
        let i=self.keys.partition_point(|k|k.time<=t).saturating_sub(1);
        let k=&self.keys[i];
        let Some(next)=self.keys.get(i+1) else {return k.start.clone()};
        if k.hold || t<=k.time {return k.start.clone()}
        let f=Fraction{key:k,t:((t-k.time)/(next.time-k.time)).clamp(0.,1.)};
        k.start.mix(k.end.as_ref().unwrap_or(&next.start),f)
    }
}
impl Sample for f32 {
    fn decode(j:&J)->Option<Self>{ let j=list(j).first().unwrap_or(j); j.is_number().then(||num(j,0.)) }
    fn mix(&self,b:&Self,f:Fraction<'_,Self>)->Self {self+(b-self)*f.dim(0)}
}
impl<const N:usize> Sample for [f32;N] {
    fn xy(&self)->Option<[f32;2]>{Some([*self.first()?,*self.get(1)?])}
    fn decode(j:&J)->Option<Self>{ let a=list(j); if a.is_empty(){return None} Some(std::array::from_fn(|i|a.get(i).map_or(0.,|n|num(n,0.)))) }
    fn mix(&self,b:&Self,f:Fraction<'_,Self>)->Self {
        if let Some((out,inc))=f.key.tangents {
            let mut t=f.dim(0);
            if let Some(dist)=&f.key.distances {
                let at=t.clamp(0.,1.)*dist[32];
                let i=dist.partition_point(|d|*d<at).clamp(1,32);
                let local=(at-dist[i-1])/(dist[i]-dist[i-1]).max(f32::EPSILON);
                t=(i as f32-1.+local)/32.;
            }
            return std::array::from_fn(|i| cubic(t,self[i],self[i]+out.get(i).copied().unwrap_or(0.),b[i]+inc.get(i).copied().unwrap_or(0.),b[i]))
        }
        std::array::from_fn(|i|self[i]+(b[i]-self[i])*f.dim(i))
    }
}
impl Sample for Vec<f32> {
    fn decode(j:&J)->Option<Self>{Some(j.as_array()?.iter().map(|v|num(v,0.)).collect())}
    fn mix(&self,b:&Self,f:Fraction<'_,Self>)->Self {self.iter().zip(b).enumerate().map(|(i,(a,b))|a+(b-a)*f.dim(i)).collect()}
}
pub(super) type Scalar=Track<f32>;
pub(super) type Pair=Track<[f32;2]>;
enum Position { Combined(Pair), Split(Scalar,Scalar) }
impl Position {
    fn at(&self,t:f32)->[f32;2]{match self {Self::Combined(p)=>p.at(t),Self::Split(x,y)=>[x.at(t),y.at(t)]}}
}
pub(super) struct Xform {
    anchor:Pair,pos:Position,scale:Pair,rotation:Scalar,skew:Scalar,axis:Scalar,pub opacity:Scalar,
}
impl Xform {
    pub fn new(j:&J)->Self {
        let p=&j["p"];
        Self{anchor:Pair::new(&j["a"],[0.;2]),pos:if flag(&p["s"]) {Position::Split(Scalar::new(&p["x"],0.),Scalar::new(&p["y"],0.))} else {Position::Combined(Pair::new(p,[0.;2]))},
            scale:Pair::new(&j["s"],[100.;2]),rotation:Scalar::new(j.get("r").unwrap_or(&j["rz"]),0.),
            skew:Scalar::new(&j["sk"],0.),axis:Scalar::new(&j["sa"],0.),opacity:Scalar::new(&j["o"],100.)}
    }
    pub fn matrix(&self,t:f32)->Transform {
        let [x,y]=self.pos.at(t); let [ax,ay]=self.anchor.at(t); let [sx,sy]=self.scale.at(t);
        let mut m=Transform::from_translate(x,y).pre_rotate(self.rotation.at(t));
        let sk=self.skew.at(t);
        if sk!=0. {let axis=self.axis.at(t); m=m.pre_rotate(-axis).pre_concat(Transform::from_skew(-sk.to_radians().tan(),0.)).pre_rotate(axis)}
        m.pre_scale(sx*0.01,sy*0.01).pre_translate(-ax,-ay)
    }
    pub fn repeated(&self,t:f32,n:f32)->Transform {
        let [x,y]=self.pos.at(t);let [ax,ay]=self.anchor.at(t);let [sx,sy]=self.scale.at(t);
        Transform::from_translate(n*x,n*y).pre_translate(ax,ay).pre_rotate(n*self.rotation.at(t)).pre_scale((sx*0.01).powf(n),(sy*0.01).powf(n)).pre_translate(-ax,-ay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test] fn easing_inverts_x() {
        let e=Ease{x1:0.,y1:1.,x2:0.,y2:1.};
        for u in [0.03f32,0.25,0.5,0.8] {assert!((e.at(u.powi(3))-(1.-(1.-u).powi(3))).abs()<0.0001)}
    }
    #[test] fn keyframe_formats_and_hold(){
        let p=Scalar::new(&json!({"k":[{"t":0,"s":[2],"e":[8]},{"t":6,"s":[11],"h":1},{"t":9,"s":[20]},{"t":19,"s":[40]}]}),0.);
        assert_eq!([p.at(-1.),p.at(3.),p.at(8.9),p.at(11.5),p.at(99.)],[2.,5.,11.,25.,40.]);
        let p=Scalar::new(&json!({"k":[{"t":0,"s":[1],"e":[5]},{"t":2}]}),0.);
        assert_eq!(p.at(2.),5.);
    }
    #[test] fn independent_easing_and_spatial_tangents(){
        let p=Pair::new(&json!({"k":[{"t":0,"s":[0,0],"o":{"x":[0,0],"y":[0,1]},"i":{"x":[1,1],"y":[1,1]}},{"t":10,"s":[1,1]}]}),[0.;2]);
        assert_eq!(p.at(5.),[0.5,0.875]);
        let p=Pair::new(&json!({"k":[{"t":0,"s":[0,0],"to":[0,10],"ti":[0,10]},{"t":10,"s":[10,0]}]}),[0.;2]);
        assert_eq!(p.at(5.),[5.,7.5]);
    }
}
