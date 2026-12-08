use comrak::adapters::{CodefenceMeta, CodefenceRendererAdapter};
use comrak::options::Plugins;
use comrak::plugins::syntect::{SyntectAdapter, SyntectAdapterBuilder};
use comrak::{Options, markdown_to_html_with_plugins};
use std::fmt::{self, Write};
use std::sync::OnceLock;

/// ```mermaid blocks bypass syntect; app.js renders them.
struct Mermaid;
impl CodefenceRendererAdapter for Mermaid {
    fn write(&self, out: &mut dyn Write, cf: &CodefenceMeta<'_>) -> fmt::Result {
        out.write_str("<pre class=\"mermaid\">")?;
        comrak::html::escape(out, cf.code)?;
        out.write_str("</pre>\n")
    }
}

fn syntect() -> &'static SyntectAdapter {
    static S: OnceLock<SyntectAdapter> = OnceLock::new();
    S.get_or_init(|| {
        SyntectAdapterBuilder::new()
            .css()
            .theme_set(syntect::highlighting::ThemeSet::new())
            .build()
    })
}

pub fn to_html(md: &str) -> String {
    let mut o = Options::default();
    let e = &mut o.extension;
    e.strikethrough = true;
    e.table = true;
    e.autolink = true;
    e.tasklist = true;
    e.footnotes = true;
    e.alerts = true;
    e.math_dollars = true;
    e.math_code = true;
    e.superscript = false;
    e.description_lists = true;
    e.header_id_prefix = Some(String::new());
    e.front_matter_delimiter = Some("---".into());
    o.render.r#unsafe = true; // raw HTML (<details>, <img align>): scripts are blocked by CSP in main.rs
    o.render.github_pre_lang = false;

    let mermaid = Mermaid;
    let mut p = Plugins::default();
    p.render.codefence_renderers.insert("mermaid".into(), &mermaid);
    p.render.codefence_syntax_highlighter = Some(syntect());
    markdown_to_html_with_plugins(md, &o, &p)
}

#[cfg(test)]
mod tests {
    #[test]
    fn renders_features() {
        let h = super::to_html(
            "# Hi\n\n```mermaid\ngraph TD; A-->B\n```\n\n```rust\nfn x() {}\n```\n\n$a^2$\n\n> [!NOTE]\n> n\n\n- [x] t\n",
        );
        assert!(h.contains("id=\"hi\""), "{h}");
        assert!(h.contains("<pre class=\"mermaid\">graph TD; A--&gt;B"), "{h}");
        assert!(h.contains("class=\"syntax-highlighting\""), "{h}");
        assert!(h.contains("data-math-style=\"inline\""), "{h}");
        assert!(h.contains("markdown-alert"), "{h}");
        assert!(h.contains("checkbox"), "{h}");
    }
}

/// Byte length of a prefix of `md` worth rendering first (≈ `target` bytes, cut at a blank line outside
/// code fences), or None when the document is small enough to render whole.
pub fn prefix_len(md: &str, target: usize) -> Option<usize> {
    if md.len() < target * 2 {
        return None;
    }
    let (mut pos, mut fence) = (0, false);
    for line in md.split_inclusive('\n') {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = !fence;
        }
        pos += line.len();
        if pos >= target && !fence && t.trim().is_empty() {
            return Some(pos);
        }
    }
    None
}

#[cfg(test)]
#[test]
fn prefix_cuts_outside_fences() {
    assert_eq!(prefix_len("short", 10), None);
    let md = format!("{}\n\n```\n{}\n\n```\n\nrest {}", "a".repeat(20), "b".repeat(30), "c".repeat(100));
    let n = prefix_len(&md, 25).unwrap();
    assert!(md[..n].ends_with("```\n\n"), "{:?}", &md[..n]); // not the blank line inside the fence
}
