//! The words an English word may be a form of: too many of them, as the dictionary knows which there are. After Readest's lemmatize/english.ts.

const IRREGULAR: &[(&str, &[&str])] = &[
    ("be", &["is", "am", "are", "was", "were", "been", "being"]),
    ("have", &["has", "had", "having"]),
    ("do", &["does", "did", "done", "doing"]),
    ("go", &["goes", "went", "gone", "going"]),
    ("say", &["said"]),
    ("get", &["got", "gotten"]),
    ("make", &["made"]),
    ("know", &["knew", "known"]),
    ("think", &["thought"]),
    ("take", &["took", "taken"]),
    ("see", &["saw", "seen"]),
    ("come", &["came"]),
    ("find", &["found"]),
    ("give", &["gave", "given"]),
    ("tell", &["told"]),
    ("feel", &["felt"]),
    ("become", &["became"]),
    ("leave", &["left"]),
    ("mean", &["meant"]),
    ("keep", &["kept"]),
    ("begin", &["began", "begun"]),
    ("show", &["showed", "shown"]),
    ("hear", &["heard"]),
    ("run", &["ran"]),
    ("bring", &["brought"]),
    ("write", &["wrote", "written"]),
    ("sit", &["sat"]),
    ("stand", &["stood"]),
    ("lose", &["lost"]),
    ("pay", &["paid"]),
    ("meet", &["met"]),
    ("learn", &["learnt"]),
    ("lead", &["led"]),
    ("understand", &["understood"]),
    ("speak", &["spoke", "spoken"]),
    ("spend", &["spent"]),
    ("grow", &["grew", "grown"]),
    ("win", &["won"]),
    ("teach", &["taught"]),
    ("buy", &["bought"]),
    ("send", &["sent"]),
    ("build", &["built"]),
    ("fall", &["fell", "fallen"]),
    ("catch", &["caught"]),
    ("draw", &["drew", "drawn"]),
    ("choose", &["chose", "chosen"]),
    ("drive", &["drove", "driven"]),
    ("break", &["broke", "broken"]),
    ("eat", &["ate", "eaten"]),
    ("drink", &["drank", "drunk"]),
    ("sing", &["sang", "sung"]),
    ("swim", &["swam", "swum"]),
    ("ring", &["rang", "rung"]),
    ("fly", &["flew", "flown"]),
    ("throw", &["threw", "thrown"]),
    ("wear", &["wore", "worn"]),
    ("tear", &["tore", "torn"]),
    ("sell", &["sold"]),
    ("hold", &["held"]),
    ("feed", &["fed"]),
    ("fight", &["fought"]),
    ("hide", &["hid", "hidden"]),
    ("ride", &["rode", "ridden"]),
    ("rise", &["rose", "risen"]),
    ("shake", &["shook", "shaken"]),
    ("steal", &["stole", "stolen"]),
    ("freeze", &["froze", "frozen"]),
    ("sleep", &["slept"]),
    ("bite", &["bit", "bitten"]),
    ("hang", &["hung"]),
    ("shoot", &["shot"]),
    ("sink", &["sank", "sunk"]),
    ("forget", &["forgot", "forgotten"]),
    ("forgive", &["forgave", "forgiven"]),
    ("lay", &["laid"]),
    ("deal", &["dealt"]),
    ("dig", &["dug"]),
    ("shine", &["shone"]),
    ("bend", &["bent"]),
    ("lend", &["lent"]),
    ("blow", &["blew", "blown"]),
    ("beat", &["beaten"]),
    ("arise", &["arose", "arisen"]),
    ("awake", &["awoke", "awoken"]),
    ("man", &["men"]),
    ("woman", &["women"]),
    ("child", &["children"]),
    ("mouse", &["mice"]),
    ("louse", &["lice"]),
    ("goose", &["geese"]),
    ("foot", &["feet"]),
    ("tooth", &["teeth"]),
    ("person", &["people"]),
    ("ox", &["oxen"]),
    ("die", &["dice"]),
    ("criterion", &["criteria"]),
    ("phenomenon", &["phenomena"]),
    ("cactus", &["cacti"]),
    ("fungus", &["fungi"]),
    ("nucleus", &["nuclei"]),
    ("radius", &["radii"]),
    ("alumnus", &["alumni"]),
    ("index", &["indices"]),
    ("matrix", &["matrices"]),
    ("vertex", &["vertices"]),
    ("appendix", &["appendices"]),
    ("good", &["better", "best", "well"]),
    ("bad", &["worse", "worst"]),
    ("far", &["further", "furthest", "farther", "farthest"]),
    ("little", &["less", "least"]),
];

pub fn english(word: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if !word.starts_with(|c: char| c.is_ascii_lowercase()) || !word.chars().all(|c| c.is_ascii_lowercase() || "'’-".contains(c)) {
        return out;
    }
    let root = word.strip_suffix('s').unwrap_or(word);
    let root = root.strip_suffix(['\'', '’']).unwrap_or(word);
    let mut push = |found: String| if found.len() > 1 && found != word && !out.contains(&found) { out.push(found) };
    push(root.into());
    if let Some((base, _)) = IRREGULAR.iter().find(|g| g.1.contains(&root)) {
        push((*base).into());
    }
    // `runn` is of `run`.
    let undouble = |stem: &str| {
        let mut back = stem.chars().rev();
        let last = back.next()?;
        (back.next() == Some(last) && "bcdfgklmnprstvz".contains(last)).then(|| stem[..stem.len() - 1].to_owned())
    };
    let without = |end: &str, least: usize| root.strip_suffix(end).filter(|_| root.len() > least);
    // More than one, and he does it.
    without("ies", 4).map(|s| push(format!("{s}y")));
    if let Some(s) = without("ves", 3) {
        push(format!("{s}f"));
        push(format!("{s}fe"));
    }
    without("ses", 3).map(|s| push(format!("{s}sis")));
    if let Some(s) = without("es", 2) {
        if s.ends_with(['s', 'x', 'z']) || s.ends_with("ch") || s.ends_with("sh") {
            push(s.into());
        }
        push(format!("{s}e"));
    }
    without("s", 1).filter(|s| !s.ends_with('s')).map(|s| push(s.into()));
    // It was done.
    without("ied", 3).map(|s| push(format!("{s}y")));
    if let Some(s) = without("ed", 2) {
        push(s.into());
        push(format!("{s}e"));
        undouble(s).map(&mut push);
    }
    // It is being done.
    without("ying", 4).map(|s| push(format!("{s}ie")));
    if let Some(s) = without("ing", 3) {
        push(s.into());
        push(format!("{s}e"));
        undouble(s).map(&mut push);
    }
    // More so, most so.
    without("iest", 4).map(|s| push(format!("{s}y")));
    without("ier", 3).map(|s| push(format!("{s}y")));
    for (end, least) in [("est", 3), ("er", 2)] {
        if let Some(s) = without(end, least) {
            push(s.into());
            push(format!("{s}e"));
            undouble(s).map(&mut push);
        }
    }
    without("ly", 2).map(|s| push(s.into()));
    out
}
