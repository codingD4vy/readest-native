//! Words of the book replaced by others: the popup for what is selected, and all rules there are. After Readest's
//! ProofreadPopup.tsx and ProofreadRules.tsx.

use crate::{
    Readest,
    dialogs::Dialog,
    field::{Field, Typed},
    lookup::{Over, beside, frame},
    settings::options,
    ui::{self, card, heading, icon},
};
use gpui::{AnyElement, Context, Div, Entity, Focusable, FontWeight, Role, SharedString, Subscription, Window, div, prelude::*, px};
use readest_core::{
    library::{lock, now},
    proofread::Rule,
    reader::{Ask, Spot},
    section::Rect,
    sync::Do,
};

/// A replacement for what is selected, being written.
pub struct Proofing {
    text: String,
    at: Vec<Rect>,
    cfi: String,
    /// The letters right before and after it.
    beside: (Option<char>, Option<char>),
    with: Entity<Field>,
    rule: Rule,
    _typed: Subscription,
}

/// The dialog of all rules: a new one, and one that is changed.
pub struct Ruling {
    new: (Rule, [Entity<Field>; 2]),
    old: Option<(Rule, [Entity<Field>; 2])>,
    _typed: Vec<Subscription>,
}

struct Moved(String, SharedString);

impl Render for Moved {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px_3().py_2().rounded_md().bg(gpui::black().opacity(0.7)).text_color(gpui::white()).text_sm().child(self.1.clone())
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether a range is in one text: its ends differ only by their letters.
fn in_one_text(cfi: &str) -> bool {
    let mut parts = cfi.trim_end_matches(')').split(',').skip(1);
    matches!((parts.next(), parts.next()), (Some(a), Some(b)) if a.split(':').next() == b.split(':').next())
}

impl Readest {
    pub fn proofread_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        let Some(s) = r.selection.clone().filter(|s| !s.text.trim().is_empty()) else { return };
        if r.fixed {
            return self.say("Replacing text is for books whose text flows.", true, cx);
        }
        let with = cx.new(|cx| Field::new("Enter text...", cx).pale(0.4));
        let _typed = cx.subscribe_in(&with, window, |this, _, typed: &Typed, window, cx| match typed {
            Typed::Enter => this.apply_proof(cx),
            Typed::Escape => {
                if let Some(r) = &mut this.reader {
                    r.close_popups();
                }
                this.focus.focus(window, cx);
                cx.notify();
            }
            _ => {}
        });
        with.focus_handle(cx).focus(window, cx);
        let whole_word = s.text.chars().any(|c| !(c.is_whitespace() || c.is_ascii_punctuation() || !c.is_alphanumeric()));
        let beside = (s.around.0.chars().next_back(), s.around.1.chars().next());
        let rule = Rule { scope: "selection".into(), whole_word, ..Default::default() };
        if let Some(r) = &mut self.reader {
            r.over = Some(Over::Proof(Proofing { text: s.text, at: s.rects, cfi: s.cfi, beside, with, rule, _typed }));
        }
        cx.notify();
    }

    fn proof(&mut self) -> Option<&mut Proofing> {
        match self.reader.as_mut()?.over.as_mut()? {
            Over::Proof(p) => Some(p),
            _ => None,
        }
    }

    fn apply_proof(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.proof() else { return };
        let text = p.text.trim();
        let unspaced = |c: char| ('\u{3040}'..='\u{30ff}').contains(&c) || ('\u{3400}'..='\u{9fff}').contains(&c) || ('\u{ac00}'..='\u{d7af}').contains(&c);
        let whole = text.chars().any(is_word) && (text.chars().any(|c| unspaced(c) || !is_word(c)) || !p.beside.0.is_some_and(is_word) && !p.beside.1.is_some_and(is_word));
        if !p.rule.is_regex && p.rule.whole_word && !whole {
            return self.say("Please select a whole word or uncheck the \"Whole word\" option.", true, cx);
        }
        let here = p.rule.scope == "selection";
        if here && !in_one_text(&p.cfi) {
            return self.say("This selection spans formatting or paragraph boundaries. Select a smaller piece of text, or choose another replacement scope.", true, cx);
        }
        let rule = Rule {
            pattern: p.text.clone(), replacement: p.with.read(cx).text().trim().to_owned(), cfi: Some(p.cfi.clone()).filter(|c| !c.is_empty()), whole_word: p.rule.whole_word && !p.rule.is_regex,
            only_for_tts: p.rule.only_for_tts && !here, ..p.rule.clone()
        };
        self.keep_rule(rule);
        if let Some(r) = &mut self.reader {
            r.close_popups();
        }
        cx.notify();
    }

    fn keep_rule(&mut self, rule: Rule) {
        let Some(hash) = self.reader.as_ref().map(|r| r.book.hash.clone()) else { return };
        lock(&self.library).add_rule(&hash, rule);
        self.rules_changed();
        self.sync.ask(Do::Changed);
    }

    fn change_rule(&mut self, id: &str, change: impl Fn(&mut Rule)) {
        let Some(hash) = self.reader.as_ref().map(|r| r.book.hash.clone()) else { return };
        lock(&self.library).change_rule(&hash, id, change);
        self.rules_changed();
        self.sync.ask(Do::Changed);
    }

    /// The page is laid out by the rules there are now.
    pub fn rules_changed(&mut self) {
        self.reset();
        if let Some(r) = &mut self.reader {
            r.rules = lock(&self.library).rules(&r.book.hash);
        }
    }

    pub fn render_proof(&self, p: &Proofing, page: (f32, f32), cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let (wide, high) = (440f32.min(page.0 - 20.), 200.);
        let (left, top, up, middle) = beside(&p.at, (wide, high), page)?;
        let small = |text: &'static str| div().flex_none().text_xs().font_weight(FontWeight::MEDIUM).text_color(t.faint(0.8)).child(text);
        let rule = &p.rule;
        let switch = |label: &'static str, on: bool, can: bool, set: fn(&mut Rule, bool), cx: &mut Context<Self>| {
            let knob = ui::switch(label, on, &t);
            div().flex().items_center().gap_2().when(!can, |el| el.opacity(0.5)).child(div().text_xs().child(label)).child(if can {
                knob.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(p) = this.proof() {
                        set(&mut p.rule, !on);
                    }
                    cx.notify();
                }))
            } else {
                knob
            })
        };
        let scopes = options([("selection", "Current selection"), ("book", "All occurrences in this book"), ("library", "All occurrences in your library")]);
        let scope = self.select("proof-scope", &rule.scope, scopes, true, cx, |this, scope, cx| {
            if let Some(p) = this.proof() {
                p.rule.scope = scope;
            }
            cx.notify();
        });
        let popup = frame(&t).left(px(left)).w(px(wide)).min_h(px(high)).text_sm().flex().flex_col().justify_between()
            .map(|el| if up { el.bottom(px(page.1 - p.at[0].y + 12.)) } else { el.top(px(top)) })
            .child(
                div().p_4().flex().flex_col().gap_4()
                    .child(
                        div().flex().items_center().gap_2().child(small("Selected text:")).child(div().flex_1().min_w_0().truncate().text_xs().font_weight(FontWeight::BOLD).text_color(t.primary).child(format!("\"{}\"", p.text.replace('\n', " "))))
                            .child(ui::button("RiListSettingsLine", 16., "Proofread Replacement Rules", &t).on_click(cx.listener(|this, _, _, cx| this.show_rules(cx)))),
                    )
                    .child(
                        div().flex().items_center().gap_2().child(small("Replace with:")).child(div().flex_1().child(ui::input(&p.with, &t).h_8().py(px(5.))))
                            .child(ui::plate("Apply", t.text, t.base100, &t).h_8().px_3().text_sm().on_click(cx.listener(|this, _, _, cx| this.apply_proof(cx)))),
                    ),
            )
            .child(
                div().px_4().flex().flex_wrap().items_center().gap_4()
                    .child(switch("Case sensitive:", rule.case_sensitive, true, |r, on| r.case_sensitive = on, cx))
                    .child(switch("Whole word:", rule.whole_word && !rule.is_regex, !rule.is_regex, |r, on| r.whole_word = on, cx))
                    .child(switch("Regex:", rule.is_regex, true, |r, on| r.is_regex = on, cx))
                    .child(switch("Only for TTS:", rule.only_for_tts && rule.scope != "selection", rule.scope != "selection", |r, on| r.only_for_tts = on, cx)),
            )
            .child(div().p_4().flex().items_center().justify_between().gap_2().child(small("Scope:")).child(div().w(px(280.)).child(scope)));
        let is = Rect { x: left, y: if up { p.at[0].y - 12. - high } else { top }, width: wide, height: high };
        Some(self.with_triangle(popup, up, middle, &is, false))
    }

    // All rules.

    pub fn show_rules(&mut self, cx: &mut Context<Self>) {
        let fields = [cx.new(|cx| Field::new("Find...", cx).at_end()), cx.new(|cx| Field::new("Replace with...", cx).at_end())];
        Field::ring(&fields, cx);
        let _typed = fields.iter().map(|f| cx.subscribe(f, |this, _, typed: &Typed, cx| match typed {
            Typed::Enter => this.add_typed_rule(cx),
            _ => cx.notify(),
        })).collect();
        if let Some(r) = &mut self.reader {
            r.close_popups();
        }
        self.ruling = Some(Ruling { new: (Rule::default(), fields), old: None, _typed });
        self.dialog = Some(Dialog::Rules);
        cx.notify();
    }

    /// What is typed is a rule, if it can be one.
    fn checked(&mut self, rule: Rule, cx: &mut Context<Self>) -> Option<Rule> {
        if rule.is_valid() {
            return Some(rule);
        }
        self.say(if rule.pattern.is_empty() { "Find pattern cannot be empty" } else { "Invalid regular expression" }, true, cx);
        None
    }

    fn add_typed_rule(&mut self, cx: &mut Context<Self>) {
        let Some(ruling) = &self.ruling else { return };
        let (rule, fields) = &ruling.new;
        let text = |i: usize| fields[i].read(cx).text().trim().to_owned();
        let rule = Rule { pattern: text(0), replacement: text(1), ..rule.clone() };
        let fields = fields.clone();
        let Some(rule) = self.checked(rule, cx) else { return };
        self.keep_rule(rule);
        fields.iter().for_each(|f| f.update(cx, |f, cx| f.set("", cx)));
        if let Some(ruling) = &mut self.ruling {
            (ruling.new.0.is_regex, ruling.new.0.only_for_tts) = (false, false);
        }
        cx.notify();
    }

    fn edit_rule(&mut self, rule: Rule, cx: &mut Context<Self>) {
        let mut field = |text: &str| {
            cx.new(|cx| {
                let mut f = Field::new("", cx);
                f.set(text, cx);
                f
            })
        };
        let fields = [field(&rule.pattern), field(&rule.replacement)];
        Field::ring(&fields, cx);
        if let Some(ruling) = &mut self.ruling {
            ruling.old = Some((rule, fields));
        }
        cx.notify();
    }

    fn save_rule(&mut self, cx: &mut Context<Self>) {
        let Some((rule, fields)) = self.ruling.as_ref().and_then(|r| r.old.as_ref()) else { return };
        let here = rule.scope == "selection";
        let pattern = fields[0].read(cx).text().to_owned();
        let rule = Rule { pattern: if here { rule.pattern.clone() } else { pattern.trim().to_owned() }, replacement: fields[1].read(cx).text().to_owned(), ..rule.clone() };
        let Some(new) = (if here { Some(rule) } else { self.checked(rule, cx) }) else { return };
        self.change_rule(&new.id.clone(), |r| *r = Rule { updated_at: r.updated_at, ..new.clone() });
        if let Some(ruling) = &mut self.ruling {
            ruling.old = None;
        }
        cx.notify();
    }

    pub fn render_rules(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (t, ruling, r) = (self.theme, self.ruling.as_ref()?, self.reader.as_ref()?);
        let (new, fields) = &ruling.new;
        let set = |on: bool, set: fn(&mut Rule, bool), label: &'static str, cx: &mut Context<Self>| {
            ui::switch(label, on, &t).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(ruling) = &mut this.ruling {
                    set(&mut ruling.new.0, !on);
                }
                cx.notify();
            }))
        };
        let typed = |f: &Entity<Field>| div().map(|el| if self.slim { el.w(px(180.)) } else { el.w(px(260.)) }).flex_none().h_5().child(f.clone());
        let scope = self.value(true, "Scope", &new.scope, options([("book", "Book"), ("library", "Library")]), cx, |this, v, _| if let Some(r) = &mut this.ruling { r.new.0.scope = v });
        let ready = !fields[0].read(cx).text().trim().is_empty();
        let adds = div().child(heading("Add Rule", &t).mt_0()).child(card([
            ui::row("Find", typed(&fields[0])),
            ui::row("Replace with", typed(&fields[1])),
            ui::row("Scope", scope),
            ui::row("Regex", set(new.is_regex, |r, on| r.is_regex = on, "Regex", cx)),
            ui::row("Case sensitive", set(new.case_sensitive, |r, on| r.case_sensitive = on, "Case sensitive", cx)),
            ui::noted("Only for TTS", "Changes the spoken text only", set(new.only_for_tts, |r, on| r.only_for_tts = on, "Only for TTS", cx), &t),
        ], &t).border_1().border_color(t.base200)).child(
            div().mt_3().flex().justify_end().child(ui::plate("Add Rule", if ready { t.text } else { t.text.opacity(0.4) }, t.base100, &t).px_5().on_click(cx.listener(|this, _, _, cx| this.add_typed_rule(cx)))),
        );
        let list = |title: &'static str, none: &'static str, rules: Vec<&Rule>, cx: &mut Context<Self>| {
            let order: Vec<String> = rules.iter().map(|r| r.id.clone()).collect();
            let rows: Vec<AnyElement> = rules.iter().map(|rule| match ruling.old.as_ref().filter(|o| o.0.id == rule.id) {
                Some((rule, fields)) => self.render_rule_edited(rule, fields, cx),
                None => self.render_replacement(rule, order.clone(), cx),
            }).collect();
            div().child(heading(title, &t)).map(|el| match rows.is_empty() {
                true => el.child(div().p_6().rounded_lg().border_1().border_dashed().border_color(t.base300).bg(t.base200.opacity(0.3)).text_center().text_size(px(ui::em(11.9))).line_height(px(ui::em(17.85))).text_color(t.faint(0.65)).child(none)),
                false => el.child(div().flex().flex_col().gap_2().children(rows)),
            })
        };
        let (here, all): (Vec<&Rule>, Vec<&Rule>) = r.rules.iter().partition(|r| r.scope == "selection");
        let body = div().map(|el| if self.slim { el.p_4() } else { el.p_6() })
            .child(div().mb_6().text_size(px(ui::em(14.))).line_height(px(ui::em(22.75))).text_color(t.faint(0.7)).child("Replace text automatically as you read or listen, in this book or your library."))
            .child(adds)
            .child(list("Selected Text Rules", "No selected text replacement rules", here, cx))
            .child(list("Book Specific Rules", "No book-level replacement rules", all, cx));
        Some(self.panel("Proofread Replacement Rules", 600., ui::tall(560.).flex().flex_col().child(ui::scrolls(div().flex_1(), div().id("rules").child(body)).pages()), cx))
    }

    fn render_replacement(&self, rule: &Rule, order: Vec<String>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (id, on) = (rule.id.clone(), rule.enabled);
        let (switched, gone, to, edited) = (id.clone(), id.clone(), id.clone(), rule.clone());
        let chip = |text: &'static str| div().flex_none().px_2().rounded_full().text_xs().bg(t.base200).child(text);
        let with = match rule.replacement.as_str() {
            "" => div().italic().text_color(t.faint(0.7)).child("(removes the text)"),
            text if text.trim().is_empty() => div().child(format!("'{text}'")),
            text => div().child(text.to_owned()),
        };
        let place = rule.cfi.clone().filter(|_| rule.scope == "selection");
        div().id(SharedString::from(format!("rule-{id}"))).relative().rounded(px(16.)).border_1().border_color(if t.eink { t.text } else { t.base200 }).bg(t.base100).flex()
            .on_drag(Moved(id, rule.pattern.clone().into()), |moved, _, _, cx| {
                let copy = Moved(moved.0.clone(), moved.1.clone());
                cx.new(|_| copy)
            })
            .drag_over::<Moved>(move |s, _, _, _| s.bg(t.base200))
            .on_drop(cx.listener(move |this, moved: &Moved, _, cx| {
                let mut order = order.clone();
                if let (Some(a), Some(b)) = (order.iter().position(|o| *o == moved.0), order.iter().position(|o| *o == to)) {
                    let one = order.remove(a);
                    order.insert(b, one);
                    for (i, id) in order.iter().enumerate() {
                        this.change_rule(id, |r| r.order = i as f64);
                    }
                }
                cx.notify();
            }))
            .child(div().relative().w_7().flex_none().flex().items_center().justify_center().cursor(gpui::CursorStyle::OpenHand).child(icon("MdDragIndicator", 16., t.faint(0.35))).child(ui::finger()))
            .child(
                div().flex_1().min_w_0().p_3().flex().flex_col().gap(px(6.)).text_sm()
                    .child(div().pr(px(136.)).font_weight(FontWeight::MEDIUM).when(!on, |el| el.text_color(t.faint(0.6))).child(rule.pattern.clone()))
                    .child(div().text_xs().text_color(t.faint(0.8)).flex().gap(px(6.)).child(div().flex_none().font_weight(FontWeight::MEDIUM).child("Replace with:")).child(with.min_w_0()))
                    .child(
                        div().flex().flex_wrap().gap(px(6.)).child(chip(match rule.scope.as_str() { "selection" => "Selection", "library" => "Library", _ => "Book" }))
                            .when(rule.is_regex, |el| el.child(chip("Regex"))).when(rule.case_sensitive, |el| el.child(chip("Case sensitive"))).when(rule.only_for_tts, |el| el.child(chip("Only for TTS"))),
                    ),
            )
            .child(
                div().absolute().top_2().right_2().flex().items_center().gap_1()
                    .child(ui::switch(if on { "Disable rule" } else { "Enable rule" }, on, &t).on_click(cx.listener(move |this, _, _, cx| {
                        this.change_rule(&switched, |r| r.enabled = !on);
                        cx.notify();
                    })))
                    .children(place.map(|cfi| ui::button("MdOutlineArrowOutward", 16., "Jump to Location", &t).size_8().on_click(cx.listener(move |this, _, _, cx| {
                        this.dialog = None;
                        this.ask(Ask::Go(Spot::Cfi(cfi.clone())));
                        cx.notify();
                    }))))
                    .child(ui::button("RiEditLine", 16., "Edit", &t).size_8().on_click(cx.listener(move |this, _, _, cx| this.edit_rule(edited.clone(), cx))))
                    .child(ui::button("RiDeleteBin7Line", 16., "Delete", &t).size_8().on_click(cx.listener(move |this, _, _, cx| {
                        this.change_rule(&gone, |r| r.deleted_at = Some(now()));
                        cx.notify();
                    }))),
            )
            .into_any_element()
    }

    fn render_rule_edited(&self, rule: &Rule, fields: &[Entity<Field>; 2], cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let here = rule.scope == "selection";
        let switch = |label: &'static str, on: bool, set: fn(&mut Rule, bool), cx: &mut Context<Self>| {
            div().flex().items_center().gap_2().text_sm().child(label).child(ui::switch(label, on, &t).on_click(cx.listener(move |this, _, _, cx| {
                if let Some((rule, _)) = this.ruling.as_mut().and_then(|r| r.old.as_mut()) {
                    set(rule, !on);
                }
                cx.notify();
            })))
        };
        let find: Div = if here { div().px_3().py_2().rounded_lg().bg(t.base200).opacity(0.6).text_sm().child(rule.pattern.clone()) } else { ui::input(&fields[0], &t) };
        let label = |text: &'static str| div().text_xs().font_weight(FontWeight::MEDIUM).text_color(t.faint(0.65)).child(text);
        div().id("rule-edited").role(Role::Group).rounded(px(16.)).border_1().border_color(if t.eink { t.text } else { t.base200 }).bg(t.base100).p_3().flex().flex_col().gap_3()
            .child(div().flex().flex_col().gap(px(6.)).child(label(if here { "Selected text" } else { "Find" })).child(find))
            .child(div().flex().flex_col().gap(px(6.)).child(label("Replace with")).child(ui::input(&fields[1], &t)))
            .when(!here, |el| {
                el.child(div().flex().flex_wrap().gap_5().child(switch("Regex", rule.is_regex, |r, on| r.is_regex = on, cx)).child(switch("Case sensitive", rule.case_sensitive, |r, on| r.case_sensitive = on, cx)).child(switch("Only for TTS", rule.only_for_tts, |r, on| r.only_for_tts = on, cx)))
            })
            .child(
                div().mt_1().flex().gap_2()
                    .child(ui::plate("Cancel", t.base200, t.text, &t).flex_1().h_8().on_click(cx.listener(|this, _, _, cx| {
                        if let Some(r) = &mut this.ruling {
                            r.old = None;
                        }
                        cx.notify();
                    })))
                    .child(ui::plate("Save", t.text, t.base100, &t).flex_1().h_8().on_click(cx.listener(|this, _, _, cx| this.save_rule(cx)))),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_text_is_told_from_several() {
        assert!(super::in_one_text("epubcfi(/6/18!/4/2/4/2,/1:255,/1:259)"));
        assert!(!super::in_one_text("epubcfi(/6/18!/4/2/4,/2/1:255,/3:2)") && !super::in_one_text(""));
    }
}
