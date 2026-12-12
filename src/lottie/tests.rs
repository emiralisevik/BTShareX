use super::Animation;
use serde_json::{json,Value};

fn animation(layers:Value)->Animation{
    Animation::from_json(json!({"w":32,"h":16,"fr":30,"ip":0,"op":30,"layers":layers}).to_string().as_bytes()).expect("test scene")
}
fn rect(x:f32,y:f32,w:f32,h:f32)->Value{json!({"ty":"rc","p":{"k":[x,y]},"s":{"k":[w,h]}})}
fn fill(rgb:[f32;3])->Value{json!({"ty":"fl","c":{"k":rgb}})}
fn red()->Value{fill([1.,0.,0.])}
fn solid(w:i32,color:&str)->Value{json!({"ty":1,"sw":w,"sh":16,"sc":color})}
fn shape(shapes:Value)->Value{json!({"ty":4,"shapes":shapes})}
fn box_path(x:i32,w:i32)->Value{json!({"v":[[x,0],[x+w,0],[x+w,16],[x,16]],"c":true})}

#[test]
fn metadata_fit_and_straight_alpha(){
    fn send_sync<T:Send+Sync>(){} send_sync::<Animation>();
    let b=json!({"w":16,"h":8,"fr":12,"ip":7,"op":31,"layers":[
        {"ty":1,"ip":7,"op":8,"sw":60,"sh":40,"sc":"#ff8000","ks":{"o":{"k":50}}}
    ]});
    let a=Animation::from_json(b.to_string().as_bytes()).unwrap();
    assert_eq!((a.width(),a.height(),a.fps(),a.frame_count(),a.duration_s()),(16.,8.,12.,24,2.));
    let image=a.render(0.,32,32);
    assert_eq!(image.get_pixel(10,4)[3],0);
    assert_eq!(image.get_pixel(10,26)[3],0);
    let p=image.get_pixel(10,10);
    assert_eq!((p[0],p[2]),(255,0));assert!(p[1].abs_diff(128)<=2 && p[3].abs_diff(128)<=1);
    assert_eq!(a.render(1.,32,32).get_pixel(10,10)[3],0);
}
#[test]
fn paint_order_and_atomic_group_opacity(){
    let group=json!({"ty":"gr","it":[rect(8.,8.,12.,12.),red(),rect(14.,8.,12.,12.),fill([0.,0.,1.]),{"ty":"tr","o":{"k":50}}]});
    let im=animation(json!([shape(json!([group]))])).render(0.,32,16);
    assert_eq!(im.get_pixel(11,8)[0],255);assert_eq!(im.get_pixel(17,8)[2],255);
    assert!(im.get_pixel(11,8)[3].abs_diff(128)<=1);
    assert_eq!(im.get_pixel(17,8)[3],im.get_pixel(11,8)[3]);
}
#[test]
fn inherited_style_and_repeater(){
    let shapes=json!([{"ty":"gr","it":[rect(3.,4.,4.,4.),{"ty":"tr","p":{"k":[1,2]}}]},
        red(),{"ty":"rp","c":{"k":3},"o":{"k":1},"tr":{"p":{"k":[6,0]},"so":{"k":100},"eo":{"k":50}}}]);
    let im=animation(json!([shape(shapes)])).render(0.,32,16);
    for (x,a) in [(4,0u8),(10,255),(16,191),(22,128)]{assert!(im.get_pixel(x,6)[3].abs_diff(a)<=1)}
}
#[test]
fn precomp_clock_parenting_clipping_and_remap(){
    let mut scene=json!({"w":32,"h":16,"fr":10,"ip":0,"op":80,"assets":[{"id":"child","layers":[
        {"ty":1,"ip":2,"op":3,"sw":32,"sh":16,"sc":"#0080ff"}
    ]}],"layers":[{"ty":0,"refId":"child","w":6,"h":5,"parent":4,"st":10,"sr":2},
        {"ty":3,"ind":4,"ks":{"p":{"s":true,"x":{"k":9},"y":{"k":3}},"o":{"k":0}}}]});
    let a=Animation::from_json(scene.to_string().as_bytes()).unwrap();
    assert_eq!(a.render(12.,32,16).get_pixel(10,4)[3],0);
    let im=a.render(14.5,32,16);
    assert_eq!(im.get_pixel(10,4)[3],255);assert_eq!(im.get_pixel(15,4)[3],0);
    scene["layers"][0]["tm"]=json!({"k":0.2});
    let a=Animation::from_json(scene.to_string().as_bytes()).unwrap();
    assert_eq!(a.render(0.,32,16).get_pixel(10,4)[3],255);
}
#[test]
fn matte_modes_use_previous_layer(){
    for (mode,inside,outside) in [(1,255u8,0),(2,0,255),(3,54,0),(4,201,255)]{
        let mut src=solid(12,"#ff0000");src["td"]=json!(1);
        let mut dst=solid(32,"#00ff00");dst["tt"]=json!(mode);
        let im=animation(json!([src,dst])).render(0.,32,16);
        assert!(im.get_pixel(2,2)[3].abs_diff(inside)<=1);assert_eq!(im.get_pixel(20,2)[3],outside);
    }
}
#[test]
fn masks_combine_and_morph(){
    let mut dst=solid(32,"#aa2288");
    dst["masksProperties"]=json!([
        {"mode":"a","pt":{"k":[{"t":0,"s":[box_path(0,20)]},{"t":10,"s":[box_path(10,20)]}]}},
        {"mode":"s","pt":{"k":box_path(10,4)}},
        {"mode":"i","inv":true,"o":{"k":50},"pt":{"k":box_path(20,12)}}
    ]);
    let im=animation(json!([dst])).render(5.,32,16);
    for (x,alpha) in [(3,0u8),(7,128),(12,0),(16,128),(22,0)]{assert!(im.get_pixel(x,8)[3].abs_diff(alpha)<=1)}
}
#[test]
fn gradient_alpha_interpolates_at_independent_offsets(){
    let grad=json!({"ty":"gf","t":1,"s":{"k":[0,0]},"e":{"k":[32,0]},
        "g":{"p":2,"k":{"k":[0,1,0,0,1,0,0,1,0,0,0.5,1,1,0]}}});
    let im=animation(json!([shape(json!([rect(16.,8.,32.,16.),grad]))])).render(0.,32,16);
    assert!(im.get_pixel(15,8)[3]>240);
    assert!(im.get_pixel(3,8)[0]>200 && im.get_pixel(28,8)[2]>200);
    assert!(im.get_pixel(28,8)[3]<70);
}
#[test]
fn malformed_inputs_and_cycles(){
    assert!(Animation::from_tgs(b"broken").is_err());
    assert!(Animation::from_json(b"[]").is_err());
    let a=animation(json!([{"ty":1,"ind":3,"parent":3,"sw":2,"sh":2},{"ty":4,"shapes":[{"ty":"unknown"},{"ty":"sh","ks":{"k":{"v":[null]}}}]}]));
    assert_eq!(a.render(f32::NAN,32,16).get_pixel(0,0)[3],0);
    assert_eq!(a.render(0.,u32::MAX,u32::MAX).width(),0);
}

/// Downloaded artwork lives outside the repository. Opt in with
/// BTSHAREX_TGS_SAMPLES and run with --ignored to exercise every fixture.
#[test]
#[ignore = "requires a directory of real TGS samples"]
fn downloaded_stickers_render()->Result<(),String>{
    let dir=std::env::var_os("BTSHAREX_TGS_SAMPLES").ok_or("Set BTSHAREX_TGS_SAMPLES")?;
    let mut count=0;
    for entry in std::fs::read_dir(dir).map_err(|e|e.to_string())?{
        let path=entry.map_err(|e|e.to_string())?.path();
        if !path.extension().is_some_and(|e|e.eq_ignore_ascii_case("tgs")){continue}
        let animation=Animation::load(&path)?;
        let mut visible=false;
        for frame in [0,animation.frame_count()/2,animation.frame_count()-1]{
            let im=animation.render(frame as f32,512,512);
            assert_eq!(im.dimensions(),(512,512));visible|=im.pixels().any(|p|p[3]!=0);
        }
        assert!(visible,"Empty artwork in {}",path.display());count+=1;
    }
    assert!(count>0,"No TGS samples found");Ok(())
}

#[test]
#[ignore]
fn render_samples_for_review() {
    let Ok(dir) = std::env::var("BTSHAREX_TGS_SAMPLES") else { return };
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let p = e.path();
        if p.extension().map(|x| x != "tgs").unwrap_or(true) {
            continue;
        }
        let a = super::Animation::load(&p).unwrap();
        let stem = p.file_stem().unwrap().to_string_lossy().to_string();
        let n = a.frame_count();
        for f in [0, n / 2, n.saturating_sub(1)] {
            a.render(f as f32, 256, 256).save(std::path::Path::new(&dir).join(format!("{stem}-{f}-now.png"))).unwrap();
        }
    }
}
