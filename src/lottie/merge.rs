//! Resolve merge operators as additive unions. Trace the union's coverage
//! contour so a subsequent stroke follows the outside edge of overlapping paths.
use std::{collections::HashMap,sync::Arc};
use tiny_skia::{FillRule,Mask,Path,PathBuilder,Point,Rect,Transform};

pub(super) fn union(paths:&[Arc<Path>])->Option<Arc<Path>>{
    if let [p]=paths{return Some(p.clone())}
    let mut bounds=paths.first()?.bounds();
    for path in &paths[1..]{
        let b=path.bounds();
        bounds=Rect::from_ltrb(bounds.left().min(b.left()),bounds.top().min(b.top()),bounds.right().max(b.right()),bounds.bottom().max(b.bottom()))?;
    }
    let scale=(1020./bounds.width().max(bounds.height())).min(4.);
    if !scale.is_finite() || scale<=0.{return None}
    let w=(bounds.width()*scale).ceil() as u32+4;
    let h=(bounds.height()*scale).ceil() as u32+4;
    let mut mask=Mask::new(w,h)?;
    let ts=Transform::from_translate(2.,2.).pre_scale(scale,scale).pre_translate(-bounds.left(),-bounds.top());
    for p in paths{mask.fill_path(p,FillRule::Winding,true,ts)}

    // Marching squares. Key horizontal/vertical grid edges independently
    // so adjacent cells share endpoints without floating point comparisons.
    let mut links=HashMap::new();
    for (row,y) in mask.data().chunks_exact(w as usize).zip(0..h-1){
        let next=&mask.data()[((y+1)*w) as usize..];
        for x in 0..w-1{
            let i=x as usize;
            let values=[row[i],row[i+1],next[i+1],next[i]];
            let case=values.iter().enumerate().fold(0,|bits,(n,v)|bits|(usize::from(*v>=128)<<n));
            let edges:&[(usize,usize)]=match case{
                1=>&[(0,3)],2=>&[(1,0)],3=>&[(1,3)],4=>&[(2,1)],5=>&[(0,3),(2,1)],6=>&[(2,0)],7=>&[(2,3)],
                8=>&[(3,2)],9=>&[(0,2)],10=>&[(1,0),(3,2)],11=>&[(1,2)],12=>&[(3,1)],13=>&[(0,1)],14=>&[(3,0)],_=>continue,
            };
            let base=(y*w+x)*2;let ids=[base,base+3,base+2*w,base+1];
            let corners=[(0.,0.),(1.,0.),(1.,1.),(0.,1.)];
            for &(a,b) in edges{
                let c=(a+1)%4;
                let f=(127.5-f32::from(values[a]))/(f32::from(values[c])-f32::from(values[a]));
                let (dx,dy)=corners[a];let (ex,ey)=corners[c];
                let p=Point::from_xy(bounds.left()+(x as f32-1.5+dx+(ex-dx)*f)/scale,bounds.top()+(y as f32-1.5+dy+(ey-dy)*f)/scale);
                links.insert(ids[a],(p,ids[b]));
            }
        }
    }
    let mut builder=PathBuilder::new();
    // Walking the sorted starting keys also gives deterministic contour order
    // for a trim operator that follows a merge.
    let mut starts:Vec<_>=links.keys().copied().collect();starts.sort_unstable();
    for start in starts{
        let mut key=start;let mut points:Vec<Point>=Vec::new();
        while let Some((p,next))=links.remove(&key){
            if let [..,a,b]=points.as_slice(){
                if (*b-*a).cross(p-*b).abs()<0.000001 && (*b-*a).dot(p-*b)>=0.{points.pop();}
            }
            points.push(p);key=next;
        }
        if let [first,rest @ ..]=points.as_slice(){
            builder.move_to(first.x,first.y);for p in rest{builder.line_to(p.x,p.y)} builder.close();
        }
    }
    builder.finish().map(Arc::new)
}
