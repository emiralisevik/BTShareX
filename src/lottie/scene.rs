//! An immutable display list in output coordinates. Each frame samples its
//! properties and expands strokes once, regardless of the raster thread count.
use tiny_skia::*;

#[derive(Clone,Copy)]
pub(super) enum Mode {Add,Subtract,Intersect}
pub(super) struct Coverage {pub path:Option<Path>,pub opacity:u8,pub invert:bool,pub mode:Mode}
#[derive(Default)]
pub(super) struct Effects {
    pub clip:Option<Path>,pub masks:Vec<Coverage>,pub matte:Option<(Option<Box<Picture>>,i64)>,
}
enum Command {
    Fill(Path,Paint<'static>,FillRule),Stack(Vec<Picture>),
    Layer(Box<Picture>,f32,Effects),
}
pub(super) struct Picture {bounds:Rect,cmd:Command}
impl Picture{
    pub fn path(path:Path,mut paint:Paint<'static>,rule:FillRule,ts:Transform)->Option<Self>{
        let path=path.transform(ts)?;
        let bounds=path.bounds().outset(1.,1.)?;
        paint.shader.transform(ts);
        Some(Self{bounds,cmd:Command::Fill(path,paint,rule)})
    }
    /// Children are stored back to front.
    pub fn stack(mut items:Vec<Self>)->Option<Self>{
        if items.len()==1{return items.pop()}
        let mut b=items.first()?.bounds;
        for p in &items[1..]{b=Rect::from_ltrb(b.left().min(p.bounds.left()),b.top().min(p.bounds.top()),b.right().max(p.bounds.right()),b.bottom().max(p.bounds.bottom()))?}
        Some(Self{bounds:b,cmd:Command::Stack(items)})
    }
    pub fn isolate(mut self,alpha:f32,effects:Effects)->Option<Self>{
        if alpha<=0.{return None}
        let bare=effects.clip.is_none() && effects.masks.is_empty() && effects.matte.is_none();
        if bare {
            if alpha>=1.{return Some(self)}
            if let Command::Fill(_,paint,_)=&mut self.cmd{paint.shader.apply_opacity(alpha);return Some(self)}
        }
        let mut bounds=self.bounds;
        if let Some(clip)=&effects.clip{bounds=bounds.intersect(&clip.bounds().outset(1.,1.)?)?}
        if let Some((source,1|3))=&effects.matte{bounds=bounds.intersect(&source.as_ref()?.bounds)?}
        Some(Self{bounds,cmd:Command::Layer(Box::new(self),alpha,effects)})
    }
    pub fn render(&self,dst:&mut Pixmap,x:i32,y:i32){
        let Some(viewport)=Rect::from_xywh(x as f32,y as f32,dst.width() as f32,dst.height() as f32) else{return};
        let Some(visible)=self.bounds.intersect(&viewport) else{return};
        match &self.cmd{
            Command::Fill(path,paint,rule)=>{
                dst.fill_path(path,paint,*rule,Transform::from_translate(-(x as f32),-(y as f32)),None)
            }
            Command::Stack(items)=>for item in items{item.render(dst,x,y)},
            Command::Layer(art,alpha,effects)=>{
                let Some(r)=visible.round_out() else{return};
                let Some(mut tmp)=Pixmap::new(r.width(),r.height()) else{return};
                art.render(&mut tmp,r.left(),r.top());
                let to_local=Transform::from_translate(-(r.left() as f32),-(r.top() as f32));
                if let Some(clip)=&effects.clip{
                    if let Some(mut mask)=Mask::new(r.width(),r.height()){
                        mask.fill_path(clip,FillRule::Winding,true,to_local);tmp.apply_mask(&mask)
                    }
                }
                apply_masks(&mut tmp,&effects.masks,to_local);
                if let Some((source,mode))=&effects.matte{
                    let Some(mut matte)=Pixmap::new(r.width(),r.height()) else{return};
                    if let Some(source)=source{source.render(&mut matte,r.left(),r.top())}
                    let mut mask=Mask::from_pixmap(matte.as_ref(),if *mode>=3{MaskType::Luminance}else{MaskType::Alpha});
                    if mode%2==0{mask.invert()} tmp.apply_mask(&mask)
                }
                let paint=PixmapPaint{opacity:*alpha,..Default::default()};
                dst.draw_pixmap(r.left()-x,r.top()-y,tmp.as_ref(),&paint,Transform::identity(),None)
            }
        }
    }
}
fn apply_masks(pix:&mut Pixmap,masks:&[Coverage],ts:Transform){
    if masks.is_empty(){return}
    let (Some(mut combined),Some(mut current))=(Mask::new(pix.width(),pix.height()),Mask::new(pix.width(),pix.height())) else{return};
    if !matches!(masks[0].mode,Mode::Add){combined.data_mut().fill(255)}
    for mask in masks{
        current.clear();
        if let Some(p)=&mask.path{current.fill_path(p,FillRule::Winding,true,ts)}
        if mask.invert{current.invert()}
        for (a,b) in combined.data_mut().iter_mut().zip(current.data()){
            let b=(*b as u32*u32::from(mask.opacity)+127)/255;let old=*a as u32;
            *a=match mask.mode{Mode::Add=>old+((255-old)*b+127)/255,Mode::Intersect=>(old*b+127)/255,Mode::Subtract=>(old*(255-b)+127)/255} as u8
        }
    }
    pix.apply_mask(&combined)
}
