use super::*;
use std::fmt::Write;
use std::os::windows::fs::MetadataExt;

#[derive(Clone)]
pub struct IndexOptions {
    pub output: String,
    pub max_depth: u32,
    pub show_sizes: bool,
    pub skip_hidden: bool,
}
impl Default for IndexOptions {
    fn default() -> Self {
        Self::from(&ToolSettings::default())
    }
}
impl From<&ToolSettings> for IndexOptions {
    fn from(c: &ToolSettings) -> Self {
        Self {
            output: c.indexer_output.clone(),
            max_depth: c.indexer_max_depth,
            show_sizes: c.indexer_show_sizes,
            skip_hidden: c.indexer_skip_hidden,
        }
    }
}
#[derive(serde::Serialize)]
struct Node {
    name: String,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    children: Vec<Node>,
}
fn scan(
    path: &Path,
    depth: u32,
    opts: &IndexOptions,
    count: &mut usize,
    p: &Progress,
) -> Res<Node> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let link = meta.file_attributes() & 0x400 != 0;
    let dir = meta.is_dir() && !link;
    let mut node = Node {
        name: path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into(),
        kind: if link {
            "link"
        } else if dir {
            "directory"
        } else {
            "file"
        },
        size: if opts.show_sizes && meta.is_file() {
            Some(meta.len())
        } else {
            None
        },
        children: vec![],
    };
    *count += 1;
    if *count % 32 == 1 {
        p.set(0., format!("Indexed {count} entries · {}", node.name));
    }
    if dir && (opts.max_depth == 0 || depth < opts.max_depth) {
        for entry in path
            .read_dir()
            .map_err(|e| format!("{}: {e}", path.display()))?
        {
            let entry = entry.map_err(err)?;
            if opts.skip_hidden
                && (entry.file_name().to_string_lossy().starts_with('.')
                    || entry.metadata().map_err(err)?.file_attributes() & 2 != 0)
            {
                continue;
            }
            node.children
                .push(scan(&entry.path(), depth + 1, opts, count, p)?);
        }
        node.children
            .sort_by_cached_key(|n| (n.kind != "directory", n.name.to_lowercase(), n.name.clone()));
    }
    Ok(node)
}
fn escaped(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            matches!(c, '\t' | '\r' | '\n') || c >= ' ' && c != '\u{fffe}' && c != '\u{ffff}'
        })
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn render(n: &Node, format: &str, prefix: &str, branch: &str, out: &mut String) {
    let size = n.size.map(|s| format!(" ({s} bytes)")).unwrap_or_default();
    match format {
        "txt" => {
            let _ = writeln!(out, "{prefix}{branch}{}{size}", n.name);
        }
        "xml" => {
            let attr = n.size.map(|s| format!(" size=\"{s}\"")).unwrap_or_default();
            let _ = write!(out, "<{} name=\"{}\"{attr}>", n.kind, escaped(&n.name));
        }
        _ => {
            out.push_str("<li>");
            if n.kind == "directory" {
                let open = if branch.is_empty() { " open" } else { "" };
                let _ = write!(
                    out,
                    "<details{open}><summary>{}</summary><ul>",
                    escaped(&n.name)
                );
            } else {
                let _ = write!(out, "{}<small>{size}</small>", escaped(&n.name));
            }
        }
    }
    let indent = if format == "txt" {
        format!(
            "{prefix}{}",
            match branch {
                "├── " => "│   ",
                "└── " => "    ",
                _ => "",
            }
        )
    } else {
        String::new()
    };
    for (i, c) in n.children.iter().enumerate() {
        render(
            c,
            format,
            &indent,
            if i + 1 == n.children.len() {
                "└── "
            } else {
                "├── "
            },
            out,
        );
    }
    match format {
        "xml" => {
            let _ = write!(out, "</{}>", n.kind);
        }
        "html" => {
            if n.kind == "directory" {
                out.push_str("</ul></details>");
            }
            out.push_str("</li>");
        }
        _ => {}
    }
}
pub fn index_folder(path: impl AsRef<Path>, opts: &IndexOptions) -> Res<String> {
    index(path.as_ref(), opts, &Progress::default())
}
fn index(path: &Path, opts: &IndexOptions, p: &Progress) -> Res<String> {
    if !path.is_dir() {
        return Err("Choose a directory".into());
    }
    let root = scan(path, 0, opts, &mut 0, p)?;
    let mut out=match opts.output.as_str(){
        "json"=>return serde_json::to_string_pretty(&root).map_err(err),
        "xml"=>"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n".to_owned(),
        "txt"=>String::new(),
        "html"=>"<!doctype html><html lang=en><meta charset=utf-8><title>Directory index</title><style>:root{color-scheme:dark}body{max-width:70rem;margin:3rem auto;padding:0 2rem;background:#16191d;color:#eef1f4;font:16px/1.7 system-ui}ul{list-style:none;padding-inline-start:1.4rem;border-left:1px solid #48505c}summary{cursor:pointer;color:#9ecfff}small{color:#acb6c4}li{overflow-wrap:anywhere}</style><h1>Directory index</h1><ul>".into(),
        other=>return Err(format!("Unsupported format: {other}"))
    };
    render(&root, &opts.output, "", "", &mut out);
    if opts.output == "html" {
        out.push_str("</ul></html>");
    }
    Ok(out)
}
#[derive(Default)]
pub struct IndexerTool {
    path: String,
    job: Job<PathBuf>,
    output: String,
}
impl IndexerTool {
    pub fn ui(&mut self, ui: &mut egui::Ui, c: &mut ToolSettings) {
        ui.heading("Directory index");
        path_input(ui, "Directory", &mut self.path, Pick::Folder);
        ui.group(|ui| {
            choice(
                ui,
                "Format",
                &mut c.indexer_output,
                &["html", "txt", "json", "xml"],
            );
            ui.add(egui::DragValue::new(&mut c.indexer_max_depth).prefix("Maximum depth  "));
            ui.small("0 includes all levels");
            ui.checkbox(&mut c.indexer_show_sizes, "Show file sizes");
            ui.checkbox(&mut c.indexer_skip_hidden, "Skip hidden entries");
        });
        if self.job.button(ui, "Create and open index") {
            let path = PathBuf::from(&self.path);
            let opts = IndexOptions::from(&*c);
            self.job.start(move |p| {
                let data = index(&path, &opts, &p)?;
                let dir = crate::paths::temp_dir();
                std::fs::create_dir_all(&dir).map_err(err)?;
                let dest = dir.join(format!(
                    "index-{:016x}.{}",
                    rand::random::<u64>(),
                    opts.output
                ));
                new_output(&dest, |f| {
                    std::io::Write::write_all(f, data.as_bytes()).map_err(err)
                })?;
                Ok(dest)
            });
        }
        if let Some(path) = self.job.poll(ui) {
            self.output = path.display().to_string();
            crate::platform::open_url(&self.output);
        }
        ui.label(&self.output);
    }
}
