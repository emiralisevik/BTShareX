catalog! {
    adjustments "Adjustments" {
        Alpha "Alpha" {
            value: f32 = 1. => number("Multiplier", 0.0..=4.0),
            addition: f32 = 0. => number("Addition", -1.0..=1.0)
        }
        BlackWhite "Black & White" {}
        Brightness "Brightness" { value: f32 = 0. => number("Brightness", -1.0..=1.0) }
        Colorize "Colorize" {
            color: Color = [255,0,0,255] => color("Tint"),
            value: f32 = 0. => number("Amount", 0.0..=1.0)
        }
        Contrast "Contrast" { value: f32 = 1. => number("Contrast", 0.0..=4.0) }
        Gamma "Gamma" { value: f32 = 1. => number("Gamma", 0.1..=5.0) }
        Grayscale "Grayscale" { value: f32 = 1. => number("Intensity", 0.0..=2.0) }
        Hue "Hue" { angle: f32 = 0. => number("Angle (°)", -360.0..=360.0) }
        Inverse "Inverse" {}
        ColorMatrix "Color matrix" { matrix: [[f32;5];4] = IDENTITY => color_matrix() }
        Polaroid "Polaroid" {}
        ReplaceColor "Replace color" {
            source: Color = WHITE => color("Source"), auto_source: bool = false => flag("Sample top-left pixel"),
            target: Color = CLEAR => color("Replacement"), threshold: u8 = 0 => number("Tolerance", 0..=255)
        }
        Saturation "Saturation" { value: f32 = 1. => number("Saturation", 0.0..=4.0) }
        SelectiveColor "Selective color" {
            light: Color = WHITE => color("Light color"), dark: Color = BLACK => color("Dark color"),
            palette_size: u32 = 10 => number("Palette size", 2..=100)
        }
        Sepia "Sepia" { value: f32 = 1. => number("Intensity", 0.0..=2.0) }
    }
    drawings "Drawings" {
        Background "Background" {
            color: Color = BLACK => color("Color"), use_gradient: bool = false => flag("Use gradient"),
            gradient: Gradient = Gradient::default() => gradient()
        }
        BackgroundImage "Background image" {
            path: String = String::new() => line("Image path"), center: bool = true => flag("Center"), tile: bool = false => flag("Tile")
        }
        Border "Border" {
            size: u32 = 1 => number("Width", 0..=512), outside: bool = true => flag("Outside"),
            dashed: bool = false => flag("Dashed"), color: Color = BLACK => color("Color")
        }
        Checkerboard "Checkerboard" {
            size: u32 = 10 => number("Square size", 1..=1024),
            color: Color = [211,211,211,255] => color("First color"), color2: Color = WHITE => color("Second color")
        }
        Image "Image" {
            path: String = String::new() => line("Image path"), placement: Placement = Placement::TopLeft => choice("Placement"),
            offset: [i32;2] = [0;2] => pair("Offset X / Y"), opacity: f32 = 1. => number("Opacity", 0.0..=1.0),
            size_mode: ImageSizeMode = ImageSizeMode::Original => choice("Size mode"), size: [u32;2] = [0;2] => pair("Width / height"),
            tile: bool = false => flag("Tile"), auto_hide: bool = false => flag("Hide if too large")
        }
        Particles "Particles" {
            folder: String = String::new() => line("Image folder"), count: u32 = 1 => number("Count", 1..=1000),
            size_min: u32 = 64 => number("Minimum size", 1..=2048), size_max: u32 = 128 => number("Maximum size", 1..=2048),
            background: bool = false => flag("Behind image")
        }
        Text "Text" { text: String = "Text watermark".into() => multiline("Text"), style: TextStyle = TextStyle::default() => text_style() }
        TextAdvanced "Text (advanced)" { text: String = "Text".into() => multiline("Text"), style: TextStyle = TextStyle { font_size: 48., placement: Placement::TopLeft, offset: [0;2], padding: 0, shadow: false, background: false, ..Default::default() } => text_style() }
    }
    filters "Filters" {
        Blur "Blur" { radius: u32 = 15 => number("Radius", 0..=256) }
        GaussianBlur "Gaussian blur" { radius: u32 = 15 => number("Radius", 0..=256) }
        ColorDepth "Color depth" { bits: u8 = 4 => number("Bits per channel", 1..=8) }
        EdgeDetect "Edge detect" {}
        Emboss "Emboss" {}
        Glow "Glow" { radius: u32 = 20 => number("Size", 0..=256), strength: f32 = 1. => number("Strength", 0.0..=8.0), color: Color = WHITE => color("Color"), offset: [i32;2] = [0;2] => pair("Offset X / Y") }
        MatrixConvolution "Matrix convolution" {
            kernel: Vec<f32> = vec![0.,0.,0.,0.,1.,0.,0.,0.,0.] => kernel(),
            factor: f32 = 1. => number("Divisor", -256.0..=256.0), offset: f32 = 0. => number("Bias", -255.0..=255.0)
        }
        MeanRemoval "Mean removal" {}
        Outline "Outline" { size: u32 = 1 => number("Width", 0..=128), padding: u32 = 0 => number("Padding", 0..=512), color: Color = BLACK => color("Color"), outline_only: bool = false => flag("Outline only") }
        Pixelate "Pixelate" { size: u32 = 10 => number("Block size", 1..=512), border_size: u32 = 0 => number("Grid width", 0..=128), border_color: Color = BLACK => color("Grid color") }
        RgbSplit "RGB split" { red: [i32;2] = [-5,0] => pair("Red X / Y"), green: [i32;2] = [0,0] => pair("Green X / Y"), blue: [i32;2] = [5,0] => pair("Blue X / Y") }
        Reflection "Reflection" {
            percentage: u32 = 20 => number("Height (%)", 1..=100), max_alpha: u8 = 255 => number("Top alpha", 0..=255),
            min_alpha: u8 = 0 => number("Bottom alpha", 0..=255), offset: i32 = 0 => number("Vertical offset", -4096..=4096),
            skew: i32 = 0 => number("Skew (px)", -4096..=4096)
        }
        Shadow "Shadow" { radius: u32 = 10 => number("Radius", 0..=256), opacity: f32 = 0.6 => number("Opacity", 0.0..=1.0), offset: [i32;2] = [0;2] => pair("Offset X / Y"), color: Color = BLACK => color("Color"), auto_resize: bool = true => flag("Expand canvas") }
        Sharpen "Sharpen" {}
        Slice "Slice" { height: [u32;2] = [10,100] => pair("Min / max slice height"), shift: [i32;2] = [0,10] => pair("Min / max shift") }
        Smooth "Smooth" {}
        TornEdge "Torn edge" { depth: u32 = 15 => number("Depth", 0..=512), range: u32 = 20 => number("Spacing", 1..=1024), sides: [bool;4] = [true;4] => sides(), curved: bool = true => flag("Curved edges") }
        WaveEdge "Wave edge" { depth: u32 = 15 => number("Depth", 0..=512), range: u32 = 20 => number("Spacing", 1..=1024), sides: [bool;4] = [true;4] => sides() }
    }
    geometry "Manipulations" {
        AutoCrop "Auto crop" { sides: [bool;4] = [true;4] => sides(), padding: u32 = 0 => number("Retain padding", 0..=4096), tolerance: u8 = 0 => number("Color tolerance", 0..=255) }
        Canvas "Canvas" { margins: [i32;4] = [0;4] => margins(), percent: bool = false => flag("Percentage margins"), color: Color = CLEAR => color("Color") }
        Crop "Crop" { margins: [i32;4] = [0;4] => margins() }
        Flip "Flip" { horizontal: bool = false => flag("Horizontal"), vertical: bool = false => flag("Vertical") }
        ForceProportions "Force proportions" { ratio: [u32;2] = [1,1] => pair("Ratio W / H"), grow: bool = true => flag("Grow canvas"), color: Color = CLEAR => color("Fill color") }
        Resize "Resize" {
            width: u32 = 250 => number("Width (0 = auto)", 0..=32768), height: u32 = 0 => number("Height (0 = auto)", 0..=32768),
            mode: ResizeMode = ResizeMode::Stretch => choice("Aspect mode"), when: ResizeWhen = ResizeWhen::Always => choice("Resize condition")
        }
        Rotate "Rotate" { angle: f32 = 0. => number("Clockwise angle (°)", -360.0..=360.0), auto_resize: bool = true => flag("Expand canvas"), color: Color = CLEAR => color("Background") }
        RoundedCorners "Rounded corners" { radius: u32 = 20 => number("Corner radius", 0..=4096) }
        Scale "Scale" { width_percent: f32 = 100. => number("Width (%)", 0.0..=1000.0), height_percent: f32 = 0. => number("Height (%)", 0.0..=1000.0) }
        Skew "Skew" { offset: [i32;2] = [0;2] => pair("Skew X / Y (px)") }
    }
}
