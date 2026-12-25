//! Where a PDF page's text shows as selected, piece by piece: pieces BOOK.pdf PAGE SCALE
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let text = readest_core::pdf::Pdf::open(args[1].as_ref()).unwrap().text(args[2].parse().unwrap());
    println!("{:?}", text.content);
    for r in text.lit(&(0..usize::MAX), args[3].parse().unwrap()) {
        println!("{} {} {} {}", r.x, r.y, r.width, r.height);
    }
}
