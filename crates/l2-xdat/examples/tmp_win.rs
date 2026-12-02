fn dump(node: &l2_xdat::Node, depth: usize) {
    let b = &node.base;
    let kind = format!("{:?}", node.kind);
    let kind = kind.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("").to_string();
    println!("{}{} [{}] size={:?} anchor={:?}", "  ".repeat(depth), b.name, kind, b.size.as_ref().map(|s| (s.width, s.height)), b.anchor.as_ref().map(|a| (a.x, a.y, format!("{:?}", a.parent), format!("{:?}", a.this))));
    for child in node.children() { dump(child, depth + 1); }
}
fn main() {
    let client = std::env::args().nth(1).unwrap();
    let data = std::fs::read(format!("{client}/system/interface.xdat")).unwrap();
    let x = l2_xdat::read_file(&data, std::path::Path::new("interface.xdat")).unwrap();
    for name in std::env::args().skip(2) {
        match x.window(&name) {
            Some(win) => { println!("== {name} size={:?}", win.base.size.as_ref().map(|s| (s.width, s.height))); for c in &win.children { dump(c, 1); } }
            None => println!("== {name}: none"),
        }
    }
}
