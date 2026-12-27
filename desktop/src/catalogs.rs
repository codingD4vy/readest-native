//! Catalogs of books on the web: those that are kept, and their pages, as in Readest's app/opds.

use crate::{
    glass::Glassy, Readest,
    dialogs::{Dialog, plain},
    field::{Field, Typed},
    integrations::apart,
    ui::{self, Fades, Raised, icon},
};
use futures::StreamExt;
use gpui::{Anchor, AnyElement, Context, Div, Entity, FontWeight, ObjectFit, RenderImage, Role, ScrollHandle, SharedString, Stateful, Task, Window, div, img, prelude::*, px};
use readest_core::{
    flow,
    homes::books,
    library::{Book, lock},
    opds::{self, Catalog, Feed, Group, Link, Nav, News, POPULAR, Page, Publication},
    web,
};
use std::{collections::HashMap, sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};

/// The catalogs are being looked through; and a window sees to that.
static CHECKS: AtomicBool = AtomicBool::new(false);
static WATCHED: AtomicBool = AtomicBool::new(false);

const NEWS: [(News, &str); 3] = [(News::Off, "Off"), (News::Show, "Show"), (News::Download, "Download")];

/// A dialog about a catalog, and the one it lies over.
pub struct Over<T> {
    pub of: T,
    pub back: Option<Box<Dialog>>,
}

/// A page that was gone to.
struct Stop {
    address: String,
    page: Option<Arc<Result<Page, String>>>,
    /// Of a feed, the book that is looked at.
    book: Option<(usize, usize)>,
    scroll: ScrollHandle,
}

pub struct Browser {
    catalog: Catalog,
    stops: Vec<Stop>,
    at: usize,
    search: Entity<Field>,
    /// What is searched for goes on a while after the last letter.
    waits: Option<Task<()>>,
    _typed: gpui::Subscription,
    covers: HashMap<String, Option<Arc<RenderImage>>>,
    _covers: Option<Task<()>>,
    /// How much of a book is here.
    getting: Option<f32>,
    /// The books that came from an address: a title may be another in the file.
    got: HashMap<String, String>,
    /// Books of a feed that are picked, and how those are got.
    picks: Option<Picks>,
    /// The first feed: it says how the catalog is searched, where others don't.
    first: Option<Arc<Result<Page, String>>>,
}

/// A catalog's fields, as they are typed.
/// Books of one feed: by their group and their place in it.
struct Picks {
    at: usize,
    books: Vec<(usize, usize)>,
    batch: Option<Batch>,
}

/// Several books to get, one after the other.
struct Batch {
    rows: Vec<(String, Vec<Link>, usize, Option<u64>)>,
    done: usize,
    busy: bool,
    /// Those that didn't come, once all were tried.
    failed: Option<Vec<String>>,
}

pub struct Form {
    id: Option<String>,
    /// Name, address, user, password, headers, and what it is.
    fields: [Entity<Field>; 6],
    self_signed: bool,
    /// Whether what its catalog changed is had again; none if nothing is had by itself.
    again: Option<bool>,
    busy: bool,
    error: Option<SharedString>,
    /// Where it was asked for.
    back: Option<Dialog>,
    _typed: Vec<gpui::Subscription>,
}

pub fn decoded(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let mut picture = readest_core::picture(bytes)?.thumbnail(480, 720).into_rgba8();
    picture.pixels_mut().for_each(|p| p.0.swap(0, 2));
    Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(picture)])))
}

impl Browser {
    fn stop(&self) -> &Stop {
        &self.stops[self.at]
    }

    fn feed(&self) -> Option<&Feed> {
        match self.stop().page.as_deref() {
            Some(Ok(Page::Feed(feed))) => Some(feed),
            _ => None,
        }
    }

    /// The book that is shown, of a feed or by itself.
    fn book(&self) -> Option<&Publication> {
        match self.stop().page.as_deref()?.as_ref().ok()? {
            Page::Book(book) => Some(book),
            Page::Feed(feed) => self.stop().book.and_then(|(g, i)| feed.groups.get(g)?.publications.get(i)),
        }
    }

    fn searches(&self) -> Option<Feed> {
        let first = self.first.as_deref().and_then(|p| match p { Ok(Page::Feed(feed)) => Some(feed), _ => None });
        self.feed().filter(|f| f.can_search()).or(first.filter(|f| f.can_search())).cloned()
    }
}

impl Readest {
    // Those that are kept.

    /// The catalogs, in Settings or in a dialog of their own.
    pub fn catalogs(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let own = &self.settings.opds_catalogs;
        let small = |label: &'static str| div().text_size(px(12.8)).line_height(px(19.2)).font_weight(FontWeight::MEDIUM).text_color(t.faint(0.65)).child(label);
        let add = div().id("add-catalog").role(Role::Button).aria_label("Add Catalog").h_8().px_3().flex().items_center().gap(px(6.)).rounded_lg().capsule().border_1().border_color(if t.eink { t.text } else { t.base200 }).text_sm().font_weight(FontWeight::MEDIUM).cursor_pointer().hover(move |s| s.bg(t.base200.opacity(0.6)).border_color(t.base300)).fades_in(t, 150.)
            .child(icon("IoAdd", 16., t.text)).child("Add Catalog").on_click(cx.listener(|this, _, _, cx| this.edit_catalog(None, cx)));
        let grid = || div().grid().grid_cols(if self.slim { 1 } else { 2 }).gap_3();
        let card = || div().min_w_0().flex().flex_col().rounded(px(16.)).bg(t.base100).border_1().border_color(if t.eink { t.text } else { t.base200 });
        let name = |c: &Catalog| {
            div().flex_1().min_w_0().flex().items_center().gap(px(6.)).text_sm().line_height(px(20.)).font_weight(FontWeight::SEMIBOLD)
                .children(c.icon.clone().map(|i| div().flex_none().child(i))).child(div().truncate().child(crate::ui::said(c.name.clone())))
        };
        let cards: Vec<AnyElement> = own.iter().enumerate().map(|(i, c)| {
            let menu = self.menu == Some(crate::Menu::Choice(c.id.clone().into()));
            let (id, edited, removed, opened) = (c.id.clone(), c.id.clone(), c.id.clone(), c.clone());
            let news = c.news();
            // ponytail: read anew each time the cards are drawn, which takes some 0.2 ms; keep it here if that is ever felt.
            let known = (news != News::Off).then(|| opds::known(&lock(&self.library).dir().to_owned(), &c.id)).unwrap_or_default();
            let (new, missed, failed) = (if news == News::Show { known.new_entry_ids.len() } else { 0 }, if news == News::Download { known.failed_entries.len() } else { 0 }, c.id.clone());
            let choice = self.value(true, SharedString::from(format!("New books {}", c.id)), NEWS.iter().find(|n| n.0 == news).map_or("", |n| n.1), NEWS.map(|n| (n.1.into(), n.1.into())).to_vec(), cx, {
                let catalog = c.clone();
                move |this, to, cx| {
                    let to = NEWS.iter().find(|n| n.1 == to).map_or(News::Off, |n| n.0);
                    // One word may bring a thousand books.
                    if news == News::Download || to == News::Download {
                        this.dialog = Some(Dialog::News(Over { of: (catalog.clone(), to), back: this.dialog.take().map(Box::new) }));
                        return cx.notify();
                    }
                    this.set_news(&catalog, to, cx);
                }
            });
            let status = div().flex().h(px(14.)).text_size(px(11.)).line_height(px(14.)).text_color(t.faint(0.55))
                .when(known.last_checked_at > 0, |el| el.child(format!("Last synced {}", crate::notes::ago(known.last_checked_at))))
                .when(missed > 0, |el| el.when(known.last_checked_at > 0, |el| el.child(div().px_1().child("·"))).child(div().id("failed").text_color(t.error()).hover(|s| s.underline()).child(format!("{missed} failed")).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.dialog = Some(Dialog::Missed(Over { of: failed.clone(), back: this.dialog.take().map(Box::new) }));
                    cx.notify();
                }))));
            card().id(("catalog", i)).p_4().gap(px(10.)).cursor_pointer().hover(move |s| s.bg(t.base300.opacity(0.6))).fades_in(t, 150.)
                .child(
                    div().flex().items_center().gap_2().child(name(c).when(new > 0, |el| el.child(div().flex_none().h_5().px_2().flex().items_center().rounded_full().bg(t.text).text_color(t.base100).text_xs().child(format!("{new} new")))))
                    .child(
                        div().relative().occlude().mr(px(-6.))
                            .child(ui::button("IoEllipsisVertical", 16., "Catalog actions", &t).size_7().on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = Some(crate::Menu::Choice(id.clone().into()));
                                cx.notify();
                            })))
                            .when(menu, |el| {
                                el.child(ui::drop_down(Anchor::TopRight, ui::menu(&t).min_w(px(128.))
                                    .child(self.pick("Edit", "", cx, move |this, _, cx| this.edit_catalog(Some(&edited), cx)))
                                    .child(self.pick("Remove", "", cx, move |this, _, _| this.set(|s| s.opds_catalogs.retain(|c| c.id != removed))))))
                            }),
                    ),
                )
                .children(c.description.clone().filter(|d| !d.is_empty()).map(|d| div().truncate().text_xs().text_color(t.faint(0.7)).child(d)))
                .child(div().truncate().text_size(px(11.)).line_height(px(16.)).text_color(t.faint(0.55)).child(c.url.clone()))
                .child(div().mt_auto().flex().flex_col().gap(px(2.))
                    .child(div().id("news").occlude().on_click(|_, _, cx| cx.stop_propagation()).flex().items_center().justify_between().gap_2().text_xs().child(div().text_color(t.faint(0.8)).child("New books")).child(choice))
                    .child(status))
                .on_click(cx.listener(move |this, _, window, cx| this.browse(opened.clone(), window, cx)))
                .into_any_element()
        }).collect();
        let known: Vec<AnyElement> = POPULAR.iter().filter(|p| !own.iter().any(|c| c.url.trim().eq_ignore_ascii_case(p.1))).map(|p| {
            let c = Catalog { name: p.0.into(), url: p.1.into(), description: Some(p.2.into()), icon: Some(p.3.into()), ..Default::default() };
            let act = |label: &'static str| div().id(SharedString::from(format!("{label} {}", p.0))).role(Role::Button).aria_label(format!("{label} {}", p.0)).px_2().py_1().flex().items_center().gap_1().rounded_md().capsule().text_xs().line_height(px(16.)).font_weight(FontWeight::MEDIUM).cursor_pointer().hover(move |s| s.bg(t.base200)).fades_in(t, 150.);
            let (added, opened) = (c.clone(), c.clone());
            card().p_4().gap(px(10.))
                .child(name(&c).flex_none())
                .child(div().line_clamp(2).text_xs().line_height(px(19.5)).text_color(t.faint(0.7)).child(p.2))
                .child(
                    div().mt_auto().pt_3().border_t_1().border_color(t.base200).flex().justify_end().gap_1()
                        .child(act("Add").child(icon("IoAdd", 16., t.text)).child("Add").on_click(cx.listener(move |this, _, _, cx| {
                            this.keep_catalog(added.clone());
                            cx.notify();
                        })))
                        .child(act("Browse").child("Browse").child(icon("MdChevronRight", 16., t.text)).on_click(cx.listener(move |this, _, window, cx| this.browse(opened.clone(), window, cx)))),
                )
                .into_any_element()
        }).collect();
        let none = own.is_empty().then(|| {
            div().p_12().rounded_lg().border_2().border_dashed().border_color(t.base300).flex().flex_col().items_center()
                .child(icon("IoBook", 48., t.faint(0.4)))
                .child(div().mt_4().mb_2().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child("No catalogs yet"))
                .child(div().mb_4().text_sm().line_height(px(20.)).text_center().text_color(t.faint(0.7)).child("Add your first OPDS catalog to start browsing books"))
                .child(ui::plate("Add Your First Catalog", t.primary, t.on_primary(), &t).h_8().px(px(13.)).on_click(cx.listener(|this, _, _, cx| this.edit_catalog(None, cx))))
        });
        div()
            .child(div().mb_3().pl_4().flex().items_center().justify_between().child(small("My Catalogs")).child(add))
            .children(none)
            .child(grid().children(cards))
            .when(!known.is_empty(), |el| el.child(div().mt_10().mb_3().pl_4().child(small("Popular Catalogs"))).child(grid().children(known)))
    }

    fn set_news(&mut self, catalog: &Catalog, news: News, cx: &mut Context<Self>) {
        self.set(|s| s.opds_catalogs.iter_mut().filter(|c| c.id == catalog.id).for_each(|c| c.set_news(news)));
        if news != News::Off {
            self.check_catalogs(true, cx);
        }
        cx.notify();
    }

    pub fn render_news(&self, catalog: &Catalog, to: News, cx: &mut Context<Self>) -> AnyElement {
        let stops = to != News::Download;
        let name = &catalog.name;
        let (title, about) = if stops { (format!("Stop auto-downloading from “{name}”?"), "New publications from this catalog will no longer be downloaded automatically.") } else {
            (format!("Auto-download from “{name}”?"), "Readest will automatically download every new publication from this catalog when the app syncs. This may download a large number of books.")
        };
        let yes = if stops { ("Turn Off", [self.theme.text, self.theme.base100]) } else { ("Enable", crate::theme::WARNING.map(crate::theme::hsla)) };
        let catalog = catalog.clone();
        self.asks(title, about.into(), yes, cx, move |this, _, cx| this.set_news(&catalog, to, cx))
    }

    /// The books of a catalog that couldn't be had.
    pub fn render_missed(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let dir = lock(&self.library).dir().to_owned();
        let missed = opds::known(&dir, id).failed_entries;
        let settle = |label: &'static str, again: bool, which: Option<String>, cx: &mut Context<Self>| {
            let (dir, id) = (dir.clone(), id.to_owned());
            let [back, front] = if again { [t.primary, t.on_primary()] } else { [t.base200, t.text] };
            ui::plate(label, back, front, &t).h_6().px_2().text_xs().on_click(cx.listener(move |this, _, _, cx| {
                opds::settle(&dir, &id, again, which.as_deref());
                if again {
                    this.check_catalogs(true, cx);
                }
                cx.notify();
            }))
        };
        let rows: Vec<Div> = missed.iter().map(|m| {
            div().p_3().flex().items_start().justify_between().gap_3().rounded_md().border_1().border_color(t.base300)
                .child(div().flex_1().min_w_0().child(div().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(ui::said(m.title.clone()))).child(div().truncate().text_xs().text_color(t.faint(0.6)).child(m.href.clone()))
                    .child(div().mt_1().text_xs().text_color(t.faint(0.5)).child(format!("Attempts: {}", m.attempts))))
                .child(div().flex_none().flex().flex_col().gap_1().child(settle("Retry", true, Some(m.entry_id.clone()), cx)).child(settle("Skip", false, Some(m.entry_id.clone()), cx)))
        }).collect();
        let body = div().px_6().pt_2().pb_6().flex().flex_col().gap_4()
            .map(|el| if rows.is_empty() { el.child(div().py_8().text_center().text_sm().text_color(t.faint(0.6)).child("No failed downloads")) } else {
                el.child(ui::scrolls(div().max_h(px(384.)), div().id("missed").flex().flex_col().gap_2().children(rows)))
                    .child(div().flex().justify_end().gap_2().child(settle("Skip all", false, None, cx).h_8()).child(settle("Retry all", true, None, cx).h_8()))
            });
        self.panel("Failed downloads", 512., body, cx)
    }

    /// Looks for new books in the catalogs whose reader wants to know of them. `asked`: what came of it is said.
    pub fn check_catalogs(&mut self, asked: bool, cx: &mut Context<Self>) {
        let catalogs: Vec<Catalog> = self.settings.opds_catalogs.iter().filter(|c| c.news() != News::Off).cloned().collect();
        if catalogs.is_empty() || CHECKS.swap(true, Relaxed) {
            return;
        }
        let library = self.library.clone();
        let (tell, mut told) = futures::channel::mpsc::unbounded();
        let done = apart(move || {
            let dir = lock(&library).dir().to_owned();
            let (mut came, mut failed) = (0, 0);
            for catalog in catalogs {
                let got = opds::check(&dir, &catalog, |file| {
                    let book = readest_core::library::take_in(&dir, file, false)?;
                    let hash = book.hash.clone();
                    let left = lock(&library).add(book);
                    let _ = tell.unbounded_send((hash, left));
                    Ok(())
                });
                flow::log("opds", true, flow::What::Books, None, got.clone().map(|n| if catalog.news() == News::Download { n } else { 0 }));
                match got {
                    Ok(count) if catalog.news() == News::Download => came += count,
                    Ok(_) => {}
                    Err(_) => failed += 1,
                }
            }
            (came, failed)
        });
        cx.spawn(async move |this, cx| {
            while let Some((hash, left)) = told.next().await {
                let _ = this.update(cx, |this, cx| {
                    this.shelf.changed(&this.library);
                    this.send_new(hash, left);
                    cx.notify();
                });
            }
            let (came, failed) = done.await.unwrap_or_default();
            CHECKS.store(false, Relaxed);
            let _ = this.update(cx, |this, cx| {
                if asked && failed > 0 {
                    this.say(format!("Failed to sync {failed} OPDS catalog(s)"), true, cx);
                } else if asked && came > 0 {
                    this.say(format!("{came} new item(s) downloaded from OPDS"), false, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// At the start, and every five minutes from then on.
    pub fn watch_catalogs(cx: &mut Context<Self>) {
        // One window does for all.
        if WATCHED.swap(true, Relaxed) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            while this.update(cx, |this, cx| { this.check_catalogs(false, cx); this.sync_shelves(cx); this.drain_inbox(cx) }).is_ok() {
                cx.background_executor().timer(Duration::from_secs(300)).await;
            }
            WATCHED.store(false, Relaxed);
        })
        .detach();
    }

    pub fn show_catalogs(&mut self) {
        (self.menu, self.dialog) = (None, Some(Dialog::Catalogs));
    }

    pub fn render_catalogs(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let head = div().mb_8().child(div().mb(px(6.)).text_size(px(18.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child("OPDS Catalogs"))
            .child(div().text_sm().line_height(px(22.)).text_color(t.faint(0.7)).child("Browse and download books from online catalogs"));
        let all = div().px_6().pb_6().child(head).child(self.catalogs(cx));
        self.panel("Online Library", 640., ui::tall(560.).flex().flex_col().child(ui::scrolls(div().flex_1(), div().id("catalogs").when(!self.slim, |el| el.pt_4()).child(all)).pages()), cx)
    }

    fn keep_catalog(&mut self, mut catalog: Catalog) {
        if catalog.id.is_empty() {
            catalog.id = readest_core::library::id();
        }
        let catalog = catalog.named();
        self.set(|s| match s.opds_catalogs.iter_mut().find(|c| c.id == catalog.id) {
            Some(c) => *c = catalog,
            None => s.opds_catalogs.insert(0, catalog),
        });
    }

    fn edit_catalog(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        let c = self.settings.opds_catalogs.iter().find(|c| Some(c.id.as_str()) == id).cloned().unwrap_or_default();
        self.show_catalog_form(c, id.map(str::to_owned), cx);
    }

    fn show_catalog_form(&mut self, c: Catalog, id: Option<String>, cx: &mut Context<Self>) {
        let again = (c.news() == News::Download).then(|| c.gets_updates());
        let mut field = |hint: &'static str, text: String, kind: u8| {
            cx.new(|cx| {
                let mut f = Field::new(hint, cx);
                f.set(text, cx);
                match kind { 1 => f.secret(), 2 => f.lines(), _ => f }
            })
        };
        let some = Option::unwrap_or_default;
        let fields = [
            field("My Calibre Library", c.name, 0), field("https://example.com/opds", c.url, 0), field("Username", some(c.username), 0), field("Password", some(c.password), 1),
            field("CF-Access-Client-Id: your-client-id\nCF-Access-Client-Secret: your-client-secret", web::typed(&c.custom_headers), 2), field("A brief description of this catalog", some(c.description), 0),
        ];
        Field::ring(&fields, cx);
        let _typed = fields.iter().map(|f| cx.subscribe(f, |this, _, typed: &Typed, cx| if let Typed::Enter = typed { this.save_catalog(cx) })).collect();
        self.form = Some(Form { id, fields, self_signed: c.allow_self_signed_cert, again, busy: false, error: None, back: self.dialog.take(), _typed });
        self.dialog = Some(Dialog::Catalog);
        cx.notify();
    }

    pub fn end_catalog(&mut self) {
        if let Some(form) = self.form.take() {
            self.dialog = form.back;
        }
    }

    /// Keeps what is typed, if there is a catalog there.
    fn save_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().filter(|f| !f.busy) else { return };
        let text: Vec<String> = form.fields.iter().map(|f| f.read(cx).text().trim().to_owned()).collect();
        let headers = match web::headers(&text[4]) {
            Ok(headers) => headers,
            Err(e) => {
                form.error = Some(e.into());
                return cx.notify();
            }
        };
        if text[0].is_empty() || text[1].is_empty() {
            return;
        }
        let old = self.settings.opds_catalogs.iter().find(|c| Some(&c.id) == form.id.as_ref()).cloned().unwrap_or_default();
        let some = |s: &str| Some(s.to_owned()).filter(|s| !s.is_empty());
        let mut catalog = Catalog {
            name: text[0].clone(), url: text[1].clone(), username: some(&text[2]), password: some(form.fields[3].read(cx).text()), custom_headers: headers, description: some(&text[5]), allow_self_signed_cert: form.self_signed, ..old
        };
        if let Some(again) = form.again {
            catalog.set_updates(again);
        }
        (form.busy, form.error) = (true, None);
        let asked = catalog.clone();
        let found = apart(move || opds::open(&asked, &asked.url).map(|_| ()));
        cx.spawn(async move |this, cx| {
            let found = found.await.unwrap_or_else(|_| Err(String::new()));
            let _ = this.update(cx, |this, cx| {
                match found {
                    Ok(()) if this.form.is_some() => {
                        this.keep_catalog(catalog);
                        this.end_catalog();
                    }
                    Err(e) => if let Some(form) = &mut this.form {
                        (form.busy, form.error) = (false, Some(e.into()));
                    },
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn render_catalog_form(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (t, form) = (self.theme, self.form.as_ref()?);
        let field = |label: &'static str, i: usize| {
            div().flex().flex_col().gap_2().child(div().px_1().text_sm().child(label)).child(ui::input(&form.fields[i], &t).when(i == 4, |el| el.h(px(96.))))
        };
        let on = form.self_signed;
        let trust = div().flex().items_center().gap_3()
            .child(ui::switch("Allow Self-Signed Certificate", on, &t).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(form) = &mut this.form {
                    form.self_signed = !on;
                }
                cx.notify();
            })))
            .child(div().flex_1().min_w_0().child(div().text_sm().child("Allow Self-Signed Certificate")).child(div().text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child("Skips certificate checks for this server. Turn it off if the server has a valid certificate")));
        let again = form.again.map(|on| {
            div().flex().items_center().gap_3()
                .child(ui::switch("Download updated items again", on, &t).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(form) = &mut this.form {
                        form.again = Some(!on);
                    }
                    cx.notify();
                })))
                .child(div().flex_1().min_w_0().child(div().text_sm().child("Download updated items again")).child(div().text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child("Download a publication again when the catalog marks it as updated")))
        });
        let body = div().px_6().pb_6().flex().flex_col().gap_4()
            .child(field("Catalog Name *", 0))
            .child(field("OPDS URL *", 1).children(form.error.clone().map(|e| div().px_1().text_xs().text_color(t.error()).child(e))))
            .child(trust).child(field("Username (optional)", 2)).child(field("Password (optional)", 3))
            .child(field("Custom Headers (optional)", 4).child(div().px_1().text_xs().text_color(t.faint(0.6)).child("Add one header per line using \"Header-Name: value\".")))
            .child(field("Description (optional)", 5))
            .children(again)
            .child(
                div().mt_2().flex().justify_end().gap_2()
                    .child(ui::plate("Cancel", t.base200, t.text, &t).on_click(cx.listener(|this, _, _, cx| {
                        this.end_catalog();
                        cx.notify();
                    })))
                    .child(if form.busy { ui::busy_plate("Validating...", true, t.primary, t.on_primary(), &t).opacity(0.6) } else { ui::plate(if form.id.is_some() { "Save" } else { "Add Catalog" }, t.primary, t.on_primary(), &t) }.on_click(cx.listener(|this, _, _, cx| this.save_catalog(cx)))),
            );
        let title = if form.id.is_some() { "Edit OPDS Catalog" } else { "Add OPDS Catalog" };
        Some(self.panel(title, 640., ui::tall(560.).flex().flex_col().child(ui::scrolls(div().flex_1(), div().id("catalog-form").child(body)).pages()), cx))
    }

    // Their pages.

    /// Opens a catalog where the shelf is.
    pub fn browse(&mut self, catalog: Catalog, window: &mut Window, cx: &mut Context<Self>) {
        if self.reader.is_some() {
            // Its pages take the shelf's place.
            self.leave_book(true, window, cx);
        }
        (self.dialog, self.menu, self.sub) = (None, None, None);
        let search = cx.new(|cx| Field::new("Search in OPDS Catalog...", cx).pale(0.5));
        let _typed = cx.subscribe(&search, |this, _, _: &Typed, cx| {
            let Some(b) = &mut this.browser else { return };
            b.waits = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = this.update(cx, |this, cx| this.search_catalog(cx));
            }));
        });
        let address = catalog.url.clone();
        opds::saw(&lock(&self.library).dir().to_owned(), &catalog.id);
        self.browser = Some(Browser { catalog, stops: Vec::new(), at: 0, search, waits: None, _typed, covers: HashMap::new(), _covers: None, getting: None, picks: None, got: HashMap::new(), first: None });
        self.visit(address, cx);
        self.focus.focus(window, cx);
    }

    fn visit(&mut self, address: String, cx: &mut Context<Self>) {
        let Some(b) = &mut self.browser else { return };
        let (catalog, asked) = (b.catalog.clone(), address.clone());
        self.arrive(address, apart(move || opds::open(&catalog, &asked)), cx);
    }

    fn search_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(b) = &self.browser else { return };
        let query = b.search.read(cx).text().trim().to_owned();
        let Some(feed) = b.searches().filter(|_| !query.is_empty()) else { return };
        let (catalog, asked) = (b.catalog.clone(), query.clone());
        self.arrive(format!("search:{query}"), apart(move || opds::search(&catalog, &feed, &asked)), cx);
    }

    /// A new page, once it is there.
    fn arrive(&mut self, address: String, page: futures::channel::oneshot::Receiver<Result<Page, String>>, cx: &mut Context<Self>) {
        let Some(b) = &mut self.browser else { return };
        b.picks = None;
        b.stops.truncate(b.at + 1);
        // One search after another is one page to go back from.
        if address.starts_with("search:") && b.stops.last().is_some_and(|s| s.address.starts_with("search:")) {
            b.stops.pop();
        }
        b.stops.push(Stop { address: address.clone(), page: None, book: None, scroll: ScrollHandle::new() });
        b.at = b.stops.len() - 1;
        let at = b.at;
        cx.spawn(async move |this, cx| {
            let page = Arc::new(page.await.unwrap_or_else(|_| Err("An error occurred".into())));
            let _ = this.update(cx, |this, cx| {
                if let Some(b) = &mut this.browser {
                    if at == 0 {
                        b.first = Some(page.clone());
                    }
                    if let Some(stop) = b.stops.get_mut(at).filter(|s| s.address == address) {
                        stop.page = Some(page);
                    }
                }
                this.get_covers(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The covers of the page that is shown, a few at a time.
    fn get_covers(&mut self, cx: &mut Context<Self>) {
        let Some(b) = &mut self.browser else { return };
        let Some(feed) = b.feed() else {
            let one = b.book().and_then(|p| p.covers.first()).cloned();
            return self.get_pictures(one.into_iter().collect(), cx);
        };
        // The small one will do, where there is one.
        let wanted: Vec<String> = feed.groups.iter().flat_map(|g| &g.publications).filter_map(|p| p.covers.last()).filter(|c| !b.covers.contains_key(*c)).cloned().collect();
        self.get_pictures(wanted, cx);
    }

    fn get_pictures(&mut self, wanted: Vec<String>, cx: &mut Context<Self>) {
        let Some(b) = self.browser.as_mut().filter(|_| !wanted.is_empty()) else { return };
        let catalog = b.catalog.clone();
        b._covers = Some(cx.spawn(async move |this, cx| {
            let mut found = futures::stream::iter(wanted)
                .map(|address| {
                    let (catalog, asked) = (catalog.clone(), address.clone());
                    let got = apart(move || opds::picture(&catalog, &asked).ok().and_then(|bytes| decoded(&bytes)));
                    async move { (address, got.await.ok().flatten()) }
                })
                .buffer_unordered(6);
            while let Some((address, picture)) = found.next().await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(b) = &mut this.browser {
                        b.covers.insert(address, picture);
                    }
                    cx.notify();
                });
            }
        }));
    }

    pub fn end_browsing(&mut self, cx: &mut Context<Self>) {
        self.browser = None;
        cx.notify();
    }

    fn step_in_catalog(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(b) = &mut self.browser else { return };
        if by < 0 && b.stops[b.at].book.take().is_some() {
            return cx.notify();
        }
        if let Some(at) = b.at.checked_add_signed(by).filter(|at| *at < b.stops.len()) {
            b.at = at;
        }
        self.get_covers(cx);
        cx.notify();
    }

    /// Pairs a book with BookOrbit's recording once it is on the shelf.
    fn pair_orbit(&self, hash: String, id: u64, cx: &mut Context<Self>) {
        let library = self.library.clone();
        cx.background_spawn(async move {
            for _ in 0..60 {
                if lock(&library).book(&hash).is_some_and(|b| b.format == "EPUB" && b.downloaded_at.is_some()) {
                    if let Err(e) = books::pair(&library, &hash, id, false) {
                        eprintln!("BookOrbit: {e}");
                    }
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }).detach();
    }

    /// Picks a book of the feed that is shown, or no longer. `only_in`: held down it is picked, and stays so.
    fn pick_book(&mut self, book: (usize, usize), only_in: bool, cx: &mut Context<Self>) {
        let Some(b) = &mut self.browser else { return };
        let at = b.at;
        let picks = b.picks.get_or_insert(Picks { at, books: Vec::new(), batch: None });
        match picks.books.iter().position(|p| *p == book) {
            Some(i) if !only_in => drop(picks.books.remove(i)),
            None => picks.books.push(book),
            _ => {}
        }
        cx.notify();
    }

    /// Asks for which file of each.
    fn ask_batch(&mut self, cx: &mut Context<Self>) {
        let own = &self.settings.bookorbit;
        let Some(b) = &mut self.browser else { return };
        let Some(Ok(Page::Feed(feed))) = b.stop().page.clone().as_deref().cloned() else { return };
        let Some(picks) = &mut b.picks else { return };
        let rows = picks.books.iter().filter_map(|&(g, i)| {
            let p = feed.groups.get(g)?.publications.get(i)?;
            let (all, best) = p.files();
            Some((if p.title.is_empty() { "Untitled".to_owned() } else { p.title.clone() }, all.into_iter().cloned().collect(), best, books::number(own, &sounds(p))))
        }).collect();
        picks.batch = Some(Batch { rows, done: 0, busy: false, failed: None });
        cx.notify();
    }

    fn batch(&mut self) -> Option<&mut Batch> {
        self.browser.as_mut()?.picks.as_mut()?.batch.as_mut()
    }

    /// Leaves the question, or what was picked. Not while books are on their way.
    pub fn leave_picks(&mut self) -> bool {
        let Some(b) = &mut self.browser else { return false };
        match b.picks.as_mut().map(|p| &mut p.batch) {
            None => return false,
            Some(Some(batch)) if batch.busy => {}
            Some(batch @ Some(_)) if batch.as_ref().is_some_and(|b| b.failed.is_none()) => *batch = None,
            Some(_) => b.picks = None,
        }
        true
    }

    fn get_batch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(catalog) = self.browser.as_ref().map(|b| b.catalog.clone()) else { return };
        let Some(batch) = self.batch().filter(|b| !b.busy && b.failed.is_none()) else { return };
        batch.busy = true;
        let all: Vec<_> = batch.rows.iter().map(|r| (r.0.clone(), r.1[r.2].clone(), r.3)).collect();
        cx.spawn_in(window, async move |this, cx| {
            let (mut failed, mut folders) = (Vec::new(), Vec::new());
            for (title, link, own) in all {
                let to = std::env::temp_dir().join(format!("readest-{}", readest_core::library::id()));
                folders.push(to.clone());
                let (catalog, from, name) = (catalog.clone(), link.href.clone(), title.clone());
                let got = apart(move || fetched(&catalog, &link, &name, &to, |_| ())).await;
                let going = this.update_in(cx, |this, window, cx| {
                    match got {
                        Ok(Ok((path, hash))) => {
                            if let Some(b) = &mut this.browser {
                                b.got.insert(from, hash.clone());
                            }
                            this.add(vec![path], false, window, cx);
                            if let Some(id) = own {
                                this.pair_orbit(hash, id, cx);
                            }
                        }
                        _ => failed.push(title),
                    }
                    if let Some(batch) = this.batch() {
                        batch.done += 1;
                    }
                    cx.notify();
                });
                if going.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(batch) = this.batch() {
                    (batch.busy, batch.failed) = (false, Some(failed));
                }
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_secs(60)).await;
            folders.into_iter().for_each(|f| drop(std::fs::remove_dir_all(f)));
        }).detach();
        cx.notify();
    }

    fn render_batch(&self, batch: &Batch, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let still = batch.busy || batch.failed.is_some();
        let rows = batch.rows.iter().enumerate().map(|(i, (title, links, chosen, _))| {
            let files = links.iter().enumerate().map(|(n, l)| {
                let on = n == *chosen;
                let back = if on { t.primary } else { t.base200 };
                ui::plate(l.format().to_uppercase(), back, if on { t.on_primary() } else { t.text }, &t).id(("file", i * 100 + n)).h_6().px_2().text_xs().when(still, |el| el.opacity(0.6)).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(row) = this.batch().filter(|b| !b.busy && b.failed.is_none()).and_then(|b| b.rows.get_mut(i)) {
                        row.2 = n;
                    }
                    cx.notify();
                }))
            });
            let files = if links.len() > 1 { div().flex_none().flex().gap_1().children(files) } else { div().flex_none().children(links.first().map(|l| l.format().to_uppercase())) };
            div().w_full().py_2().flex().items_center().justify_between().gap_3().when(i > 0, |el| el.border_t_1().border_color(t.faint(0.1))).child(div().flex_1().min_w_0().child(ui::said(title.clone()))).child(files)
        });
        let part = batch.done as f32 / batch.rows.len().max(1) as f32;
        let progress = still.then(|| {
            div().py_3().flex().items_center().gap_3()
                .child(div().flex_1().h_2().rounded_full().overflow_hidden().bg(t.faint(0.15)).child(div().h_full().rounded_full().bg(t.primary).w(gpui::relative(part))))
                .child(div().flex_none().child(ui::said(format!("{} / {}", batch.done, batch.rows.len()))))
        });
        let failed = batch.failed.as_ref().filter(|f| !f.is_empty()).map(|f| div().py_2().text_color(t.error()).child(div().child("Failed to download:")).child(ui::said(f.join(", "))));
        let list = ui::scrolls(div().max_h(px(320.)), div().id("batch").flex().flex_col().children(rows));
        let does = cx.listener(|this, _, window, cx| if this.batch().is_some_and(|b| b.failed.is_some()) { this.leave_picks(); cx.notify() } else { this.get_batch(window, cx) });
        let buttons = div().flex().justify_end().gap_2()
            .when(batch.failed.is_none(), |el| el.child(ui::cancel(&t).when(batch.busy, |el| el.opacity(0.5)).on_click(cx.listener(|this, _, _, cx| { this.leave_picks(); cx.notify() }))))
            .child(ui::answer(if batch.failed.is_some() { "Done" } else { "Download" }, [t.primary, t.on_primary()], &t).when(batch.busy, |el| el.opacity(0.5)).on_click(does));
        let sheet = div().w_full().max_w(px(512.)).p_4().rounded_xl().bg(t.base100).lined(&t).raised(&t, Styled::shadow_xl).flex().flex_col().gap_3().text_sm()
            .child(div().text_center().font_weight(FontWeight::BOLD).child("Download Selected Books")).child(list).children(progress).children(failed).child(buttons);
        div().absolute().inset_0().occlude().p_4().flex().items_center().justify_center().bg(gpui::black().opacity(0.4)).child(ui::springs(crate::motion::DIALOG, sheet)).into_any_element()
    }

    fn get_book(&mut self, link: Link, title: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.browser.as_mut().filter(|b| b.getting.is_none()) else { return };
        // A shop's page, or one to borrow at, is for the browser.
        if link.format().is_empty() && link.kind.starts_with("text/html") {
            return cx.open_url(&link.href);
        }
        b.getting = Some(0.);
        let catalog = b.catalog.clone();
        let to = std::env::temp_dir().join(format!("readest-{}", readest_core::library::id()));
        let (tell, mut told) = futures::channel::mpsc::unbounded();
        let folder = to.clone();
        let from = link.href.clone();
        // BookOrbit's own recording of it comes with it.
        let own = b.book().and_then(|p| books::number(&self.settings.bookorbit, &sounds(p)));
        let done = apart(move || {
            fetched(&catalog, &link, &title, &folder, |part| drop(tell.unbounded_send(part)))
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Some(part) = told.next().await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(b) = &mut this.browser {
                        b.getting = Some(part);
                    }
                    cx.notify();
                });
            }
            let done = done.await.unwrap_or_else(|_| Err("Download failed".into()));
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(b) = &mut this.browser {
                    b.getting = None;
                }
                match done {
                    Ok((path, hash)) => {
                        let added = hash.clone();
                        if let Some(b) = &mut this.browser {
                            b.got.insert(from, hash);
                        }
                        this.add(vec![path], false, window, cx);
                        if let Some(id) = own {
                            this.pair_orbit(added, id, cx);
                        }
                    }
                    Err(e) => this.say(e, true, cx),
                }
                cx.notify();
            });
            // The library has a copy of its own by then, or can't have one.
            cx.background_executor().timer(Duration::from_secs(60)).await;
            let _ = std::fs::remove_dir_all(to);
        })
        .detach();
        cx.notify();
    }

    pub fn render_browser(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let Some(b) = &self.browser else { return div().into_any_element() };
        let stop = b.stop();
        let room = f32::from(Self::room(window).width);
        let book = b.book();
        let body = match stop.page.as_deref() {
            None => self.middle(div().child(ui::spinner(28., t.text, &t)).child(div().mt_4().font_weight(FontWeight::SEMIBOLD).child("Loading..."))),
            Some(Err(e)) => {
                let address = stop.address.clone();
                self.middle(
                    div().max_w(px(448.)).child(div().mb_4().text_xl().font_weight(FontWeight::BOLD).text_color(t.error()).child("Cannot Load Page"))
                        .child(div().mb_4().text_center().text_color(t.faint(0.7)).child(if e.is_empty() { "An error occurred".to_owned() } else { e.clone() }))
                        .child(ui::plate("Reload Page", t.primary, t.on_primary(), &t).on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(b) = &mut this.browser {
                                b.stops.truncate(b.at + 1);
                                b.stops.pop();
                                b.at = b.stops.len().saturating_sub(1);
                            }
                            match address.strip_prefix("search:") {
                                Some(_) => this.search_catalog(cx),
                                None => this.visit(address.clone(), cx),
                            }
                        }))),
                )
            }
            _ if let Some(book) = book => self.render_publication(b, book, cx),
            _ => self.render_feed(b, b.feed().expect("a feed"), room, cx),
        };
        div().relative().size_full().flex().flex_col().bg(t.base100).text_color(t.text)
            .child(self.render_browser_bar(b, book.is_none(), window, cx))
            .children(b.picks.as_ref().and_then(|p| p.batch.as_ref()).map(|batch| gpui::deferred(self.render_batch(batch, cx))))
            .child(ui::scrolls(div().flex_1().min_h_0(), div().id(("catalog-page", b.at * 2 + usize::from(book.is_some()))).track_scroll(&stop.scroll).child(body)))
            .into_any_element()
    }

    fn middle(&self, inside: Div) -> AnyElement {
        div().w_full().pt(px(220.)).flex().justify_center().child(inside.flex().flex_col().items_center()).into_any_element()
    }

    fn render_browser_bar(&self, b: &Browser, lists: bool, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let act = |name: &'static str, label: &'static str, size: f32, can: bool| ui::button(name, size, label, &t).occlude().when(!can, |el| el.opacity(0.4).cursor_default());
        let (back, on) = (b.at > 0 || b.stop().book.is_some(), b.at + 1 < b.stops.len());
        let typed = !b.search.read(cx).text().is_empty();
        let can_search = b.searches().is_some();
        let list = self.settings.opds_view_mode == "list";
        let kept = self.settings.opds_catalogs.iter().any(|c| c.url == b.catalog.url);
        let home = cx.listener(|this, _, _, cx| {
            if let Some(b) = &mut this.browser {
                b.search.update(cx, |f, cx| f.set("", cx));
                b.at = 0;
                b.stops[0].book = None;
            }
            cx.notify();
        });
        let clear = cx.listener(|this, _, _, cx| {
            if let Some(b) = &mut this.browser {
                b.search.update(cx, |f, cx| f.set("", cx));
                (b.waits, b.at) = (None, 0);
            }
            cx.notify();
        });
        crate::drags_window(div().id("catalog-bar")).h_12().flex_none().px_2().flex().items_center()
            .child(act("IoChevronBack", "Back", 24., back).on_click(cx.listener(|this, _, _, cx| this.step_in_catalog(-1, cx))))
            .child(act("IoChevronForward", "Forward", 24., on).on_click(cx.listener(|this, _, _, cx| this.step_in_catalog(1, cx))))
            .child(act("IoHome", "Home", 20., true).ml_2().on_click(home))
            .child(
                div().flex_1().mx_5().occlude().h_7().pl_3().pr_2().flex().items_center().gap_3().rounded_full().map(|el| if t.eink { el.lined(&t) } else { el.bg(t.base300.opacity(0.45)) }).when(!can_search, |el| el.opacity(0.5))
                    .child(icon("FaSearch", 14., t.faint(0.5)))
                    .child(div().flex_1().min_w_0().h_5().text_sm().font_weight(FontWeight::LIGHT).when(can_search, |el| el.child(b.search.clone())).when(!can_search, |el| el.text_color(t.faint(0.5)).child("Search in OPDS Catalog...")))
                    .when(typed, |el| el.child(div().id("clear-catalog").role(Role::Button).aria_label("Clear Search").cursor_pointer().child(icon("IoMdCloseCircle", 16., t.faint(0.5))).on_click(clear))),
            )
            .when(lists, |el| {
                el.child(act(if list { "IoGridOutline" } else { "IoListOutline" }, if list { "Grid" } else { "List" }, 20., true).on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.opds_view_mode = if list { "grid" } else { "list" }.into());
                    cx.notify();
                })))
            })
            .when(!kept, |el| {
                el.child(act("IoAdd", "Add to My Catalogs", 20., true).on_click(cx.listener(|this, _, _, cx| {
                    let Some(c) = this.browser.as_ref().map(|b| b.catalog.clone()) else { return };
                    this.keep_catalog(c);
                    let kept = this.settings.opds_catalogs.first().cloned();
                    if let (Some(b), Some(c)) = (&mut this.browser, kept) {
                        b.catalog = c;
                    }
                    this.say("Catalog added successfully", crate::Said::Done, cx);
                })))
            })
            .child(act("MdClose", "Go to Library", 20., true).ml_1().on_click(cx.listener(|this, _, _, cx| this.end_browsing(cx))))
            .children(self.window_buttons(window).map(|w| div().ml_2().child(w)))
    }

    fn cover_of(&self, b: &Browser, address: Option<&String>, title: &str) -> Div {
        let t = self.theme;
        let picture = address.and_then(|a| b.covers.get(a)).cloned().flatten();
        div().bg(t.base200).overflow_hidden().flex().items_center().justify_center().map(|el| match picture {
            Some(picture) => el.child(img(picture).size_full().object_fit(ObjectFit::Cover)),
            None => el.child(div().p_2().text_xs().text_center().line_clamp(4).text_color(t.faint(0.5)).child(title.to_owned())),
        })
    }

    fn render_feed(&self, b: &Browser, feed: &Feed, room: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let picks = b.picks.as_ref().filter(|p| p.at == b.at);
        let selects = feed.groups.iter().flat_map(|g| &g.publications).any(|p| !p.files().0.is_empty()).then(|| match picks {
            None => ui::plate("", gpui::transparent_black(), t.text, &t).id("Select").aria_label("Select").h_8().px_3().gap(px(6.)).text_sm().child(icon("PiSelectionAll", 16., t.text)).child("Select").on_click(cx.listener(|this, _, _, cx| {
                if let Some(b) = &mut this.browser {
                    b.picks = Some(Picks { at: b.at, books: Vec::new(), batch: None });
                }
                cx.notify();
            })).into_any_element(),
            Some(p) => {
                let any = !p.books.is_empty();
                div().flex().flex_none().items_center().gap_2()
                    .child(div().mr_2().flex().items_center().gap_1().text_sm().text_color(t.faint(0.7)).child(icon("MdCheckCircle", 16., t.faint(0.7))).child(p.books.len().to_string()))
                    .child(ui::plate("Cancel", gpui::transparent_black(), t.text, &t).h_8().px_3().text_sm().on_click(cx.listener(|this, _, _, cx| { this.leave_picks(); cx.notify() })))
                    .child(ui::plate("Download", t.primary, t.on_primary(), &t).h_8().px_3().text_sm().when(!any, |el| el.opacity(0.4)).on_click(cx.listener(move |this, _, _, cx| if any { this.ask_batch(cx) }))).into_any_element()
            }
        });
        let sides = !feed.facets.is_empty() && room >= 1024.;
        let wide = room - if sides { 280. } else { 0. } - 32.;
        let list = self.settings.opds_view_mode == "list";
        let columns = |steps: [usize; 4]| steps[if room < 640. { 0 } else if room < 1024. { 1 } else if room < 1280. { 2 } else { 3 }];
        let cell = |n: usize| ((wide - 16. * (n - 1) as f32) / n as f32).floor();
        let (nav, pubs) = (cell(columns([2, 3, 4, 5])), cell(columns([3, 4, 5, 6])));
        let title = |text: &str| if text.is_empty() { "Untitled".to_owned() } else { text.to_owned() };
        let goes = |item: &Nav, id: SharedString, cx: &mut Context<Self>| -> Stateful<Div> {
            let to = item.href.clone();
            div().id(id).role(Role::Button).aria_label(title(&item.title)).flex().items_center().gap_3().cursor_pointer()
                .child(
                    div().flex_1().min_w_0().child(div().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(title(&item.title)))
                        .children(item.count.map(|n| div().text_xs().text_color(t.faint(0.6)).child(format!("{n} items"))))
                        .when(!item.says.is_empty(), |el| el.child(div().mt_1().truncate().text_xs().text_color(t.faint(0.7)).child(item.says.replace('\n', " ")))),
                )
                .child(icon("IoChevronForward", 20., t.faint(0.4)))
                .on_click(cx.listener(move |this, _, _, cx| this.visit(to.clone(), cx)))
        };
        let says = |p: &Publication| usize::from(!p.authors.is_empty()) + usize::from(p.series.is_some());
        let most = feed.groups.iter().flat_map(|g| &g.publications).map(says).max().unwrap_or(0);
        // Only the name is cut: by the number volumes are told apart.
        let series = |p: &Publication| p.series.clone().map(|(name, number)| {
            div().flex().text_xs().text_color(t.faint(0.7)).child(div().min_w_0().truncate().child(name)).children(number.map(|n| div().flex_none().child(format!("\u{a0}#{n}"))))
        });
        let section = |g: usize, group: &Group, cx: &mut Context<Self>| {
            let head = (!group.title.is_empty()).then(|| {
                let all = group.all.clone();
                div().px_4().pt_4().mb_4().flex().items_center().justify_between().child(div().text_size(px(if list { 18. } else { 24. })).line_height(px(32.)).font_weight(FontWeight::BOLD).child(crate::ui::said(group.title.clone())))
                    .children(all.map(|all| ui::link("View All", t.text).id(("all", g)).on_click(cx.listener(move |this, _, _, cx| this.visit(all.clone(), cx)))))
            });
            let to: Vec<AnyElement> = group.navigation.iter().enumerate().map(|(i, item)| {
                let el = goes(item, format!("nav-{g}-{i}").into(), cx);
                if list { el.w_full().px_4().py_3().border_b_1().border_color(t.faint(0.15)).hover(move |s| s.bg(t.base200)) } else { el.w(px(nav)).flex_none().p_4().rounded_lg().border_1().border_color(if t.eink { t.text } else { t.base300 }).hover(move |s| s.bg(t.base200.opacity(0.5))) }.into_any_element()
            }).collect();
            let books: Vec<AnyElement> = group.publications.iter().enumerate().map(|(i, p)| {
                let cover = self.cover_of(b, p.covers.last(), &p.title);
                let (gets, on) = (!p.files().0.is_empty(), picks.map(|k| k.books.contains(&(g, i))));
                // As on the shelf: what is picked is darker, and what can be has a mark.
                let cover = cover.relative().when_some(on.filter(|_| gets), |el, on| {
                    let (name, color) = if on { ("MdCheckCircle", t.blue()) } else { ("MdCheckCircleOutline", crate::theme::hsla(0xd1d5db)) };
                    el.when(on, |el| el.child(div().absolute().inset_0().bg(gpui::black().opacity(0.3)))).child(div().absolute().bottom_1().right_1().child(icon(name, if list { 16. } else { 24. }, color)))
                });
                let entity = cx.entity().downgrade();
                let holds = gets.then(|| div().absolute().inset_0().child(ui::held(move |_, _, cx| entity.update(cx, |this, cx| this.pick_book((g, i), true, cx)).is_ok())));
                let el = div().id(SharedString::from(format!("book-{g}-{i}"))).role(Role::Button).aria_label(p.series.as_ref().map_or(title(&p.title), |(name, n)| format!("{}, {name}{}", title(&p.title), n.as_ref().map(|n| format!(" #{n}")).unwrap_or_default()))).relative().cursor_pointer().children(holds).when(on.is_some() && !gets, |el| el.opacity(0.4)).on_click(cx.listener(move |this, _, _, cx| {
                    if this.browser.as_ref().is_some_and(|b| b.picks.is_some()) {
                        if gets { this.pick_book((g, i), false, cx) }
                        return;
                    }
                    if let Some(b) = &mut this.browser {
                        let at = b.at;
                        b.stops[at].book = Some((g, i));
                    }
                    let large = this.browser.as_ref().and_then(|b| b.book()?.covers.first().filter(|c| !b.covers.contains_key(*c)).cloned());
                    this.get_pictures(large.into_iter().collect(), cx);
                    cx.notify();
                }));
                if list {
                    el.w_full().px_4().py_2().flex().items_center().gap_3().border_b_1().border_color(t.faint(0.15)).hover(move |s| s.bg(t.base200)).child(cover.h_12().w_8().flex_none().rounded(px(2.)))
                        .child(div().flex_1().min_w_0().text_sm().child(div().font_weight(FontWeight::SEMIBOLD).child(title(&p.title))).when(!p.authors.is_empty(), |el| el.child(div().text_xs().text_color(t.faint(0.7)).child(p.by()))).children(series(p)))
                } else {
                    el.w(px(pubs)).flex_none().child(cover.w_full().h(px(pubs * 41. / 28.)).rounded(px(2.)).raised(&t, Styled::shadow_md))
                        .child(
                            div().py_3().child(div().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(title(&p.title)))
                                .when(!p.authors.is_empty(), |el| el.child(div().truncate().text_xs().text_color(t.faint(0.7)).child(p.by())))
                                .children(series(p))
                                // So all cards are as high as the highest.
                                .children((says(p)..most).map(|_| div().h_4())),
                        )
                }.into_any_element()
            }).collect();
            let grid = |all: Vec<AnyElement>| div().when(!list, |el| el.px_4().pb_6().flex().flex_wrap().gap_4()).children(all);
            div().children(head).when(!to.is_empty(), |el| el.child(grid(to))).when(!books.is_empty(), |el| el.child(grid(books)))
        };
        let groups: Vec<Div> = feed.groups.iter().enumerate().map(|(g, group)| section(g, group, cx)).collect();
        let pages = [("First", "first"), ("Previous", "previous"), ("Next", "next"), ("Last", "last")].map(|(label, rel)| (label, feed.to(rel).map(str::to_owned)));
        let turns = pages.iter().any(|p| p.1.is_some()).then(|| {
            div().flex().justify_center().gap_2().py_4().children(pages.into_iter().map(|(label, to)| {
                let can = to.is_some();
                let sign = |name| icon(name, 16., t.text);
                let el = ui::plate("", t.base200, t.text, &t).id(label).h_8().px_3().gap_1().aria_label(label).when(!can, |el| el.opacity(0.4).cursor_default());
                match label {
                    "First" => el.child(sign("MdKeyboardDoubleArrowLeft")),
                    "Previous" => el.child(sign("IoChevronBack")).child("Previous"),
                    "Next" => el.child("Next").child(sign("IoChevronForward")),
                    _ => el.child(sign("MdKeyboardDoubleArrowRight")),
                }
                .on_click(cx.listener(move |this, _, _, cx| if let Some(to) = &to { this.visit(to.clone(), cx) }))
            }))
        });
        let filters = sides.then(|| {
            div().w(px(256.)).flex_none().px_4().child(div().mb_4().flex().items_center().gap_2().child(icon("IoFilter", 20., t.text)).child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child("Filters")))
                .children(feed.facets.iter().enumerate().map(|(k, (name, links))| {
                    div().mb_6().when(!name.is_empty(), |el| el.child(div().mb_2().text_sm().font_weight(FontWeight::MEDIUM).text_color(t.faint(0.7)).child(name.clone())))
                        .children(links.iter().enumerate().map(|(i, l)| {
                            let (on, to) = (l.is_on(), l.href.clone());
                            div().id(("facet", k * 1000 + i)).role(Role::Button).mb_1().px_3().py(px(6.)).rounded(px(2.)).flex().justify_between().text_sm().cursor_pointer()
                                .map(|el| if on { el.bg(t.primary).text_color(t.solid).font_weight(FontWeight::MEDIUM) } else { el.hover(move |s| s.bg(t.base200)) }).fades_in(t, 150.)
                                .child(div().truncate().child(title(&l.title))).children(l.count.map(|n| div().ml_2().text_xs().opacity(0.7).child(n.to_string())))
                                .on_click(cx.listener(move |this, _, _, cx| this.visit(to.clone(), cx)))
                        }))
                }))
        });
        div().child(div().px_4().pt_6().pb_4().flex().flex_wrap().items_start().justify_between().gap_2().child(div().min_w_0().when(!feed.title.is_empty(), |el| el.child(div().text_xl().font_weight(FontWeight::BOLD).child(crate::ui::said(feed.title.clone())))).when(!feed.subtitle.is_empty(), |el| el.child(div().mt_1().text_sm().text_color(t.faint(0.7)).child(crate::ui::said(feed.subtitle.clone()))))).children(selects))
            .child(div().flex().gap_6().children(filters).child(div().flex_1().min_w_0().children(groups).children(turns)))
            .into_any_element()
    }

    /// Puts an audiobook of a catalog on the shelf, and plays it from there.
    fn play_from_catalog(&mut self, book: Book, hrefs: Vec<String>, cover: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let book = books::own(&self.settings.bookorbit, book, &hrefs);
        let known = lock(&self.library).book(&book.hash).filter(|b| b.deleted_at.is_none()).cloned();
        let new = known.is_none();
        let book = known.unwrap_or(book);
        if new {
            lock(&self.library).add(book.clone());
            self.shelf.changed(&self.library);
            if let (Some(cover), Some(b)) = (cover, &self.browser) {
                let (catalog, library, hash) = (b.catalog.clone(), self.library.clone(), book.hash.clone());
                let came = crate::integrations::apart(move || opds::cover_for(&library, &catalog, &cover, &hash));
                cx.spawn(async move |this, cx| {
                    let _ = came.await;
                    let _ = this.update(cx, |this, cx| {
                        this.shelf.changed(&this.library);
                        cx.notify();
                    });
                }).detach();
            }
        }
        self.browser = None;
        self.open_book(&book.hash, window, cx);
        cx.notify();
    }

    fn render_publication(&self, b: &Browser, p: &Publication, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let wanted = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        let got: Vec<&String> = p.links.iter().filter_map(|l| b.got.get(&l.href)).collect();
        let own = lock(&self.library).books().find(|b| b.deleted_at.is_none() && b.downloaded_at.is_some() && (got.contains(&&b.hash) || wanted(&b.title) == wanted(&p.title))).map(|b| b.hash.clone());
        let busy = b.getting.is_some();
        let mut buttons: Vec<AnyElement> = Vec::new();
        for (k, ways) in p.ways().into_iter().enumerate() {
            let (best, title) = (ways[0].clone(), p.title.clone());
            let id: SharedString = format!("more-formats-{k}").into();
            let open = self.menu == Some(crate::Menu::Choice(id.clone()));
            let more = ways.len() > 1;
            let pill = |label: String, solid: bool| {
                let (back, front) = if solid { (t.text, t.solid) } else { (t.base200, t.text) };
                ui::plate(label.clone(), back, front, &t).id(SharedString::from(format!("{label}-{k}"))).min_w(px(80.)).when(busy, |el| el.opacity(0.5))
            };
            if let Some(hash) = own.clone() {
                buttons.push(pill("Open & Read".into(), true).rounded(px(24.)).on_click(cx.listener(move |this, _, window, cx| {
                    this.browser = None;
                    this.open_book(&hash, window, cx);
                })).into_any_element());
            }
            let label = if own.is_some() { "Download Again".into() } else { best.label() };
            let get = pill(label, own.is_none()).on_click(cx.listener({
                let title = title.clone();
                move |this, _, window, cx| this.get_book(best.clone(), title.clone(), window, cx)
            }));
            let get = if more { get.rounded_l(px(24.)).rounded_r_none() } else { get.rounded(px(24.)) };
            let arrow = more.then(|| {
                let (back, front) = if own.is_none() { (t.text, t.solid) } else { (t.base200, t.text) };
                let lines: Vec<_> = ways.iter().map(|l| {
                    let label = if l.title.is_empty() { if l.format().is_empty() { "Download".into() } else { l.format().to_uppercase() } } else { l.title.clone() };
                    let (link, title) = (l.clone(), title.clone());
                    self.pick(label, "", cx, move |this, window, cx| this.get_book(link.clone(), title.clone(), window, cx))
                }).collect();
                div().relative().child(ui::plate("", back, front, &t).id(id.clone()).aria_label("More formats").w_10().px_0().rounded_l_none().rounded_r(px(24.)).child(icon("MdArrowDropDown", 20., front)).on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = Some(crate::Menu::Choice(id.clone()));
                    cx.notify();
                }))).when(open, |el| el.child(ui::drop_down(Anchor::TopRight, ui::menu(&t).children(lines))))
            });
            buttons.push(div().flex().gap(px(1.)).child(get).children(arrow).into_any_element());
        }
        if let Some(book) = opds::audiobook(&b.catalog, p) {
            let (cover, hrefs) = (p.covers.first().cloned(), sounds(p));
            buttons.push(ui::plate("Play", t.base200, t.text, &t).min_w(px(80.)).rounded(px(24.)).on_click(cx.listener(move |this, _, window, cx| this.play_from_catalog(book.clone(), hrefs.clone(), cover.clone(), window, cx))).into_any_element());
        }
        let nothing = buttons.is_empty().then(|| div().text_sm().text_color(t.faint(0.6)).child("No downloadable format available"));
        let by: Vec<AnyElement> = p.authors.iter().enumerate().flat_map(|(i, (name, to))| {
            let own = div().id(("author", i)).child(name.clone()).when_some(to.clone(), |el, to| el.cursor_pointer().hover(|s| s.underline()).on_click(cx.listener(move |this, _, _, cx| this.visit(to.clone(), cx))));
            [(i > 0).then(|| div().child(" & ").into_any_element()), Some(own.into_any_element())].into_iter().flatten()
        }).collect();
        let cover = self.cover_of(b, p.covers.iter().find(|c| b.covers.get(*c).is_some_and(Option::is_some)), &p.title).h(px(256.)).w(px(256. * 28. / 41.)).flex_none().raised(&t, Styled::shadow_lg);
        let facts: Vec<Div> = [("Publisher", p.publisher.clone()), ("Published", crate::dialogs::published(&p.published)), ("Language", p.languages.iter().map(|l| crate::dialogs::language(l)).collect::<Vec<_>>().join(", ")), ("Identifier", p.identifier.clone())].into_iter().filter(|f| !f.1.is_empty()).map(|(name, value)| {
            div().flex().py(px(10.)).border_b_1().border_color(t.base200).child(div().w_32().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(t.faint(0.6)).child(name)).child(div().flex_1().min_w_0().child(value))
        }).collect();
        let tags = p.subjects.iter().map(|tag| {
            div().max_w_full().h_6().px_2().flex().items_center().gap_1().rounded_full().border_1().border_color(t.text).text_xs().child(icon("IoPricetag", 12., t.text)).child(div().truncate().child(tag.clone()))
        }).collect::<Vec<_>>();
        div().px_6().py_6().flex().flex_col()
            .child(
                div().mb_6().flex().items_start().gap_6().child(cover).child(
                    div().min_h(px(256.)).flex_1().min_w_0().flex().flex_col().justify_between()
                        .child(
                            div().when(!p.subtitle.is_empty(), |el| el.child(div().mb_1().text_sm().text_color(t.faint(0.6)).child(crate::ui::said(p.subtitle.clone())))).child(div().mb_2().font_weight(FontWeight::BOLD).child(crate::ui::said(p.title.clone())))
                                .child(div().flex().flex_wrap().text_sm().text_color(t.faint(0.7)).children(by)),
                        )
                        .children(nothing)
                        .child(div().flex().flex_wrap().items_center().gap_2().children(buttons).children(b.getting.filter(|g| *g > 0.).map(|g| div().text_sm().child(format!("{:.0}%", g * 100.))))),
                ),
            )
            .child(
                div().max_w(px(576.)).flex().flex_col().gap_6()
                    .when(!p.about.is_empty(), |el| el.child(div().text_sm().line_height(px(24.)).child(plain(&p.about))))
                    .child(div().text_sm().children(facts))
                    .when(!tags.is_empty(), |el| el.child(div().child(div().mb_3().text_sm().font_weight(FontWeight::SEMIBOLD).child("Tags")).child(div().flex().flex_wrap().gap_2().children(tags)))),
            )
            .into_any_element()
    }

    pub fn catalogs_page(&self, cx: &mut Context<Self>) -> Div {
        div().child(self.trail("Integrations", "OPDS Catalogs", cx)).child(self.about("Browse and download books from online catalogs.")).child(self.catalogs(cx))
    }
}

/// A file of a catalog, and what the library will know it by.
fn fetched(catalog: &Catalog, link: &Link, title: &str, folder: &std::path::Path, told: impl FnMut(f32)) -> Result<(std::path::PathBuf, String), String> {
    let path = opds::download(catalog, link, title, folder, told);
    flow::told("opds", true, flow::What::Books, Some(title), &path);
    let path = path?;
    let hash = readest_core::library::hash(&path).map_err(|e| e.to_string())?;
    Ok((path, hash))
}

/// Where the recordings of an entry are.
fn sounds(p: &Publication) -> Vec<String> {
    p.links.iter().filter(|l| l.gets().is_some() && l.sound().is_some()).map(|l| l.href.clone()).collect()
}
