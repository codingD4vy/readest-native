//! A page's text as it is laid over it, as JSON, with what is selected between some places on it: to compare with Readest's
//! own code. `pieces FILE PAGE SCALE`.
use readest_core::pdf::{PathEl, Pdf};
use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (page, scale) = (args[2].parse().unwrap(), args[3].parse::<f32>().unwrap());
    let text = Pdf::open(args[1].as_ref()).unwrap().text(page);
    let (runs, sizes) = text.describe(scale);
    let mut seed = 7u64;
    let mut random = |most: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % most.max(1)
    };
    let places: Vec<usize> = text.content.char_indices().filter(|(_, c)| !c.is_whitespace()).map(|(i, _)| i).collect();
    let mut selections: Vec<Value> = Vec::new();
    for _ in 0..if places.is_empty() { 0 } else { 60 } {
        let a = random(places.len());
        let far = if random(3) == 0 { 2000 } else { 200 };
        let b = (a + 1 + random(far)).min(places.len() - 1);
        let range = places[a]..places[b];
        let shape: String = text.shape(&range, scale).elements().iter().map(|e| match e {
            PathEl::MoveTo(p) => format!("M{:.1} {:.1}", p.x, p.y),
            PathEl::LineTo(p) => format!("L{:.1} {:.1}", p.x, p.y),
            PathEl::QuadTo(a, p) => format!("Q{:.1} {:.1} {:.1} {:.1}", a.x, a.y, p.x, p.y),
            _ => "Z".into(),
        }).collect();
        let covered = text.layout().covered(&range);
        selections.push(json!({ "from": range.start, "to": range.end, "shape": shape, "text": text.text_of(&range), "covered": [covered.start, covered.end] }));
    }
    let mut carets: Vec<Value> = Vec::new();
    for _ in 0..200 {
        let (x, y) = (random((sizes.0 * scale) as usize) as f32, random((sizes.1 * scale) as usize) as f32);
        let from = text.layout().runs.get(random(text.layout().runs.len())).map(|r| r.piece);
        let mut last = from;
        if !text.is_on(x / scale, y / scale) {
            carets.push(json!({ "x": x, "y": y, "from": from, "at": text.caret(x / scale, y / scale, &mut last), "piece": last }));
        }
    }
    println!("{}", json!({ "content": text.content, "runs": runs, "sorted": text.layout().sorted, "selections": selections, "carets": carets }));
}
