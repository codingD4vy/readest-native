//! What Clean Read Aloud leaves out of a PDF: `aloud FILE [FROM] [TO]`; with `all`, what it reads, too.
use readest_core::{pdf::{Pdf, furniture::{AROUND, Sheet, cuts}}, speech::{skips::Skips, text::lines_of_page}};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let pdf = Pdf::open(args[1].as_ref()).expect("a PDF");
    let n = |i: usize, or: usize| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(or);
    let (from, to) = (n(2, 0), n(3, usize::MAX).min(pdf.pages()));
    let begun = std::time::Instant::now();
    let texts: Vec<_> = (from..to).map(|p| pdf.text(p)).collect();
    let read = begun.elapsed();
    let sheets: Vec<Sheet> = (from..to).map(|p| Sheet::of(p, pdf.size(p).1, &texts[p - from])).collect();
    let short = |s: &str| s.trim().chars().take(70).collect::<String>().replace('\n', " / ");
    for page in from..to {
        let near = &sheets[(page - from).saturating_sub(AROUND + 1)..(page - from + AROUND + 2).min(sheets.len())];
        let all = cuts(page, near, Skips { furniture: true, marks: true, brackets: Some(true), notes: true });
        println!("{}: {}", page + 1, all.out.iter().map(|r| format!("<{}>", short(&texts[page - from].content[r.clone()]))).collect::<Vec<_>>().join(" "));
        if args.iter().any(|a| a == "all") {
            lines_of_page(page, &texts[page - from], None, &all).iter().for_each(|l| println!("    {}", short(&l.spoken())));
        }
    }
    eprintln!("{} pages: text {:?}, the rest {:?}", to - from, read, begun.elapsed() - read);
}
