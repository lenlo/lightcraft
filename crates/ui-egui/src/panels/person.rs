//! A person's page in the People view: only cropped faces, never whole photos. First the faces already named, then a
//! "More" section with the unnamed faces that look like them (best first). As in the photo grids, a click selects a
//! suggestion (Shift-click a range) and a double click opens its photo; the bar above confirms or hides what is
//! selected, and ✓✓ on a face selects it and every one before it. Confirmed faces are selected the same way, and the
//! bar takes the name off them ("Not Jane Doe"), keeping them out of that person's suggestions for the session.
//!
//! The engine does the looking (`faces.person`); this draws it. Only the rows on screen ask for a face render.

use std::sync::Arc;

use craft::theme::{ControlSize, Variant};
use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show as _, ShowContainer as _, Trigger};
use craft::ui::controls::disclosure::DisclosureGlyph;
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::primitives::IconSpec;
use egui::{Align2, Color32, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};
use serde_json::{Value, json};

use super::detail::host;
use crate::LightcraftApp;
use crate::theme::Tokens;
use crate::widgets::register_response;
use craft::theme::TypeRole;

const PAD: f32 = 20.0;
/// How many look-alikes More asks for: the most `faces.person` gives. The engine scores every unnamed face whatever the
/// number, so a long list costs little more than a short one, and "all above" reaches further down.
const MORE: usize = 1000;
const SECTION_H: f32 = 56.0;

/// One face: which photo, which of its regions, the box to show it by, and (for the "More" faces) how alike.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub photo: u64,
    pub index: usize,
    pub rect: lightcraft_geom::Rect,
    pub score: f32,
}

/// What `faces.person` said about one person.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PersonPage {
    pub name: String,
    pub total: usize,
    /// Their faces in the whole library, when the page shows a part of it.
    pub in_library: usize,
    pub confirmed: Arc<[Face]>,
    pub more: Vec<Face>,
    /// Recognition is on, so an empty "More" means "none yet" and not "not looking".
    pub ready: bool,
    pub pending: usize,
    pub updating: bool,
    pub matching: (usize, usize),
}

fn face_of(v: &Value) -> Option<Face> {
    let rect = |r: &Value| Some(lightcraft_geom::Rect { x0: r["x0"].as_f64()?, y0: r["y0"].as_f64()?, x1: r["x1"].as_f64()?, y1: r["y1"].as_f64()? });
    Some(Face {
        photo: v["photo"].as_u64()?,
        index: usize::try_from(v["index"].as_u64()?).ok()?,
        // shown by the detector's box when the scan has one: every face equally close
        rect: rect(&v["view"]).or_else(|| rect(&v["rect"]))?,
        score: v["score"].as_f64().unwrap_or(0.0) as f32,
    })
}

/// The engine's answer as a page (anything that does not make sense is left out).
pub fn parse(v: &Value) -> PersonPage {
    let faces = |k: &str| v[k].as_array().map(|a| a.iter().filter_map(face_of).collect::<Vec<_>>()).unwrap_or_default();
    PersonPage {
        name: v["name"].as_str().unwrap_or("").to_string(),
        total: v["total"].as_u64().map_or(0, |n| usize::try_from(n).unwrap_or(0)),
        in_library: v["inLibrary"].as_u64().map_or(0, |n| usize::try_from(n).unwrap_or(0)),
        confirmed: faces("confirmed").into(),
        more: faces("more"),
        ready: v["ready"] == true,
        pending: v["pendingPhotos"].as_u64().map_or(0, |n| usize::try_from(n).unwrap_or(0)),
        updating: v["complete"] == false,
        matching: (
            v["matching"]["done"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0),
            v["matching"]["total"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0),
        ),
    }
}

/// Whether the view shows a part of the library, so that a person's page can show that or everything.
fn narrowed(app: &LightcraftApp) -> bool {
    let filter = &app.session.filter;
    app.session.people_follow_source() || lightcraft_catalog::Filter { person: None, ..filter.clone() } != Default::default()
}

/// What the view shows before its filter bar: the source, and the folder a folder source shows.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    source: lightcraft_engine::LibrarySource,
    browse: Option<lightcraft_engine::Browse>,
    library_folder: Option<String>,
}

impl Place {
    fn of(s: &lightcraft_engine::Session) -> Self {
        Place { source: s.source, browse: s.browse.clone(), library_folder: s.library_folder.clone() }
    }
}

/// A person's photos in the grid (Show photos), and how to get back to their page.
#[derive(Clone, Debug, PartialEq)]
pub struct PhotosOf {
    /// As the filter names them: a rename changes both.
    pub(crate) name: String,
    library: u64,
    here: Place,
    /// The page showed the whole library's faces: the folder and filter it was opened in, put back on the way back.
    before: Option<(Place, lightcraft_catalog::Filter)>,
}

impl PhotosOf {
    /// Whether the view still shows this person's photos (maybe narrowed further).
    pub(crate) fn shown(&self, s: &lightcraft_engine::Session) -> bool {
        self.library == s.library_generation() && self.here == Place::of(s) && s.filter.person.as_deref() == Some(self.name.as_str())
    }
}

/// `view.personPhotos {name, everywhere?}`: a person's photos in the grid, of the photos the view shows or (`everywhere`) of
/// the whole library. Back (Escape) goes to their page.
pub(crate) fn show_photos(app: &mut LightcraftApp, name: &str, everywhere: bool) -> Result<Value, String> {
    let before = everywhere.then(|| (Place::of(&app.session), app.session.filter.clone()));
    if everywhere {
        app.run("library.clearFilter", json!({}))?;
        app.run("library.source", json!({"kind": "all"}))?;
    }
    let shown = app.run("library.filter", json!({"person": name}))?;
    app.ui.view = app.ui.grid();
    app.ui.person_photos =
        Some(PhotosOf { name: name.to_string(), library: app.session.library_generation(), here: Place::of(&app.session), before });
    Ok(shown)
}

/// Back from a person's photos to their page as it was, without the person filter. Whether there was a page to go to.
pub(crate) fn back_from_photos(app: &mut LightcraftApp) -> bool {
    let Some(p) = app.ui.person_photos.take().filter(|p| p.shown(&app.session)) else { return false };
    let everywhere = p.before.is_some();
    if let Some((place, filter)) = p.before {
        put_back(&mut app.session, place, filter);
    }
    app.session.filter.person = None;
    app.session.keep_active_in_view();
    app.ui.view = crate::state::ViewMode::People;
    app.ui.person_page = Some(p.name);
    app.ui.person_everywhere = everywhere.then(|| crate::caches::people_place(&app.session));
    true
}

/// Show `place` with `filter` again (an album deleted meanwhile: the library).
fn put_back(s: &mut lightcraft_engine::Session, place: Place, filter: lightcraft_catalog::Filter) {
    let gone = matches!(place.source, lightcraft_engine::LibrarySource::Album(a) if s.catalog.album(a).is_none());
    s.source = if gone { lightcraft_engine::LibrarySource::All } else { place.source };
    s.browse = place.browse;
    s.library_folder = place.library_folder;
    s.filter = filter;
}

/// Which photos the view shows, and whether a person's page shows the whole library's faces.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    place: Place,
    filter: lightcraft_catalog::Filter,
    everywhere: bool,
}

impl Shown {
    pub(crate) fn of(app: &LightcraftApp) -> Self {
        Shown { place: Place::of(&app.session), filter: app.session.filter.clone(), everywhere: app.ui.person_everywhere.is_some() }
    }
}

/// What the People view listed the faces of when a photo was opened from it, and what opening it showed instead (the
/// person's photos, or the photo's own folder). People lists the faces of what the view shows, so going back to it from
/// the photo shows the first again.
#[derive(Clone, Debug)]
pub struct OpenedFrom {
    before: Shown,
    opened: (Place, lightcraft_catalog::Filter),
}

impl OpenedFrom {
    /// The photo is open now; `before` is what was shown before.
    pub(crate) fn now(app: &LightcraftApp, before: Shown) -> Self {
        OpenedFrom { before, opened: (Place::of(&app.session), app.session.filter.clone()) }
    }

    /// The session's filter follows a renamed person, and so do the filters here: nothing else was chosen to see.
    pub(crate) fn follow_rename(&mut self, same: impl Fn(&str) -> bool, to: &str) {
        for person in [&mut self.before.filter.person, &mut self.opened.1.person] {
            if person.as_deref().is_some_and(&same) {
                *person = Some(to.to_string());
            }
        }
    }

    /// Show it again, with the photo looked at last kept active when it is among its photos, unless the user has since
    /// chosen something else to see.
    fn put_back(self, app: &mut LightcraftApp) {
        if self.opened.0 != Place::of(&app.session) || self.opened.1 != app.session.filter {
            return;
        }
        put_back(&mut app.session, self.before.place, self.before.filter);
        app.session.keep_active_in_view();
        app.ui.person_everywhere = self.before.everywhere.then(|| crate::caches::people_place(&app.session));
    }
}

/// What the page's faces are from: the photos the view shows ([`crate::caches::people_place`]), or `None`, the whole library.
fn scope(app: &LightcraftApp) -> Option<String> {
    if !narrowed(app) {
        return None;
    }
    let scope = crate::caches::people_place(&app.session);
    (app.ui.person_everywhere.as_ref() != Some(&scope)).then_some(scope)
}

/// The page for `name`, asked for again only when the catalog changed, or (while the scan runs) at most once a second
/// as it learns more faces.
fn page_for(app: &mut LightcraftApp, name: &str, now: f64) -> Arc<PersonPage> {
    let (rev, indexed) = (app.session.catalog.revision, app.session.face_index_generation());
    // (with an "in the last…" rule, the minute counts too)
    let scope = scope(app).map(|_| app.caches.people_scope(&app.session));
    if let Some((n, r, i, at, page)) = &app.caches.person_page
        && n == name
        && app.caches.person_page_scope == scope
        && *r == rev
        && !page.updating
        && ((*i == indexed && page.pending == 0) || now - *at < 1.0)
    {
        return page.clone();
    }
    // (the confirmed faces are kept while only the suggestions are asked for again, for this scope only)
    let previous = app
        .caches
        .person_page
        .as_ref()
        .filter(|(n, r, i, _, page)| n == name && *r == rev && (page.updating || *i == indexed) && app.caches.person_page_scope == scope);
    let retained = previous.map(|(_, _, i, _, page)| (*i, page.clone()));
    let v = app
        .session
        .execute(
            "faces.person",
            &json!({"name": name, "scope": scope.as_ref().map(|_| "view"), "more": MORE, "budgetMs": 4, "moreOnly": retained.is_some()}),
        )
        .unwrap_or(Value::Null);
    let mut page = parse(&v);
    let confirmed_indexed = if let Some((i, previous)) = retained {
        page.name = previous.name.clone();
        page.total = previous.total;
        page.in_library = previous.in_library;
        page.confirmed = previous.confirmed.clone();
        i
    } else {
        indexed
    };
    let page = Arc::new(page);
    let old = app.caches.person_page.as_ref().filter(|c| c.0 == name).map(|c| c.4.clone());
    forget_replaced(&mut app.ui, name, old.as_deref(), &page);
    app.caches.person_page = Some((name.to_string(), rev, confirmed_indexed, now, page.clone()));
    app.caches.person_page_scope = scope;
    page
}

/// Unselects the suggestions on `name`'s page that are gone from `new` or replaced since `old` (a new detection reuses
/// its number, so a box that moved is another face), and no Shift-click range starts from one, as on the unnamed side.
/// While `new` is still being matched, a face it doesn't list may be on its way: it stays selected, with its box, until
/// the list is complete.
fn forget_replaced(ui: &mut crate::state::UiState, name: &str, old: Option<&PersonPage>, new: &PersonPage) {
    let mut known = std::mem::take(&mut ui.more_awaited);
    if ui.more_selected.0 != name {
        return;
    }
    let rects = |p: &PersonPage| p.more.iter().map(|f| ((f.photo, f.index), f.rect)).collect::<std::collections::HashMap<_, _>>();
    known.extend(old.map(rects).unwrap_or_default());
    let (updating, new) = (new.updating, rects(new));
    let same = |k: &(u64, usize)| new.get(k).map_or(updating, |r| known.get(k).is_none_or(|o| o == r));
    ui.more_selected.1.retain(same);
    ui.more_anchor = ui.more_anchor.filter(same);
    if let Some((_, selected, anchor)) = &mut ui.more_before_click {
        selected.retain(same);
        *anchor = anchor.filter(same);
    }
    if updating {
        known.retain(|k, _| !new.contains_key(k));
        ui.more_awaited = known;
    }
}

#[derive(PartialEq)]
enum Hit {
    Nothing,
    /// opened by a double click (`double`), whose first click selected or unselected the face, or by Return
    Open {
        double: bool,
    },
    /// a suggested face opened: the loupe shows it in its own folder, not among the person's photos
    OpenMore,
    /// a suggested face clicked: select it or not (with Shift, a range)
    Select {
        shift: bool,
    },
    SelectAbove,
}

/// The current, session-visible candidates at or above the selected score. The score, not the tile position, is the
/// boundary: a later tile with an equal score belongs to the batch too.
fn at_or_above(more: &[&Face], score: f32) -> Vec<(u64, usize)> {
    more.iter().filter(|f| f.score >= score).map(|f| (f.photo, f.index)).collect()
}

/// Whether every shown suggestion at or above `score` is selected already, so ✓✓ there would unselect them.
fn all_above_selected(app: &LightcraftApp, name: &str, more: &[&Face], score: f32) -> bool {
    app.ui.more_selected.0 == name && at_or_above(more, score).iter().all(|k| app.ui.more_selected.1.contains(k))
}

/// ✓✓ (or A) on a suggestion: select it and every shown one at or above its score, for the bar's Confirm or Hide, or
/// unselect them all when they all are selected already. Names nothing by itself.
fn select_above(app: &mut LightcraftApp, name: &str, more: &[&Face], score: f32) {
    let unselect = all_above_selected(app, name, more, score);
    if app.ui.more_selected.0 != name {
        app.ui.more_selected = (name.to_string(), Default::default());
    }
    let batch = at_or_above(more, score);
    app.ui.confirmed_selected.clear();
    if unselect {
        for k in &batch {
            app.ui.more_selected.1.remove(k);
        }
    } else {
        app.ui.more_selected.1.extend(batch);
    }
}

/// The page-scoped A key takes precedence over View ▸ Visualize Spots only for a visible More tile. Called before the
/// general shortcut dispatcher, using the previous frame's registered rectangles as the pointer's target.
pub(crate) fn handle_bulk_key(app: &mut LightcraftApp, ctx: &egui::Context) -> bool {
    if app.ui.view != crate::state::ViewMode::People || app.ui.dialog.is_some() || ctx.text_edit_focused() {
        return false;
    }
    let Some(name) = app.ui.person_page.clone() else { return false };
    if !ctx.input(|i| i.modifiers == egui::Modifiers::NONE && i.key_pressed(egui::Key::A)) {
        return false;
    }

    let Some((cached_name, cached_revision, _, _, page)) = &app.caches.person_page else { return false };
    if *cached_name != name || *cached_revision != app.session.catalog.revision || app.caches.person_page_scope != scope(app) {
        return false;
    }
    let page = page.clone();
    let pointer = ctx.pointer_hover_pos();
    let target = page
        .more
        .iter()
        .filter(|f| !hidden(&app.ui, &name, f))
        .find(|f| {
            let widget = format!("more-face:{}:{}", f.photo, f.index);
            app.widgets.iter().any(|(id, rect)| id == &widget && pointer.is_some_and(|p| rect.contains(p)))
        })
        .or_else(|| {
            page.more.iter().filter(|f| !hidden(&app.ui, &name, f)).find(|f| {
                // the tile or any of its badges
                ctx.memory(|m| ["more-face", "more-face-above"].iter().any(|salt| m.has_focus(egui::Id::unique((*salt, f.photo, f.index)))))
            })
        });
    let Some(target) = target else { return false };
    let more: Vec<&Face> = page.more.iter().filter(|f| !hidden(&app.ui, &name, f)).collect();
    select_above(app, &name, &more, target.score);
    true
}

/// Whether `f` is hidden from `person`'s suggestions (for this session). People are grouped ignoring capitalization, and so
/// is this.
fn hidden(ui: &crate::state::UiState, person: &str, f: &Face) -> bool {
    ui.dismissed_faces.get(&(person.trim().to_lowercase(), f.photo)).is_some_and(|boxes| boxes.contains(&f.rect))
}

/// Hide `f` from `person`'s suggestions for this session.
fn hide_face(ui: &mut crate::state::UiState, person: &str, f: &Face) {
    if !hidden(ui, person, f) {
        ui.dismissed_faces.entry((person.trim().to_lowercase(), f.photo)).or_default().push(f.rect);
    }
}

/// A click on confirmed face number `i` of `confirmed`: select it or not, or with Shift every one from the last one
/// clicked. Suggestions and confirmed faces are not selected together: they have different things to do.
fn select_confirmed(app: &mut LightcraftApp, confirmed: &[Face], i: usize, shift: bool) {
    let Some(f) = confirmed.get(i) else { return };
    app.ui.more_selected.1.clear();
    // the face clicked before, where it is now (confirming suggestions adds faces to the list)
    let anchor = app.ui.confirmed_anchor.filter(|_| shift).and_then(|k| confirmed.iter().position(|g| (g.photo, g.index) == k));
    let selected = &mut app.ui.confirmed_selected;
    match anchor {
        Some(a) => selected.extend(confirmed.get(a.min(i)..=a.max(i)).unwrap_or_default().iter().map(|f| (f.photo, f.index))),
        None => {
            if !selected.remove(&(f.photo, f.index)) {
                selected.insert((f.photo, f.index));
            }
            app.ui.confirmed_anchor = Some((f.photo, f.index));
        }
    }
}

/// Open `photo` in the loupe among the photos of its own folder, as Show in Folders does, with no filter, so the
/// photos next to it are the ones taken with it, not the folder or album shown last. A photo in no folder of the library
/// (a demo scene, one on the startup disk's root) opens among the whole library. Used for faces still to be named.
pub(crate) fn open_in_its_folder(app: &mut LightcraftApp, photo: u64) {
    let _ = app.run("library.clearFilter", json!({}));
    if app.run("app.showInFolders", json!({"id": photo})).is_err() {
        let _ = app.run("library.source", json!({"kind": "all"}));
    }
    let _ = app.run("library.select", json!({"ids": [photo], "active": photo}));
    let _ = app.run("view.detail", json!({}));
}

/// Open `photo` in the loupe among the photos the view shows, only `person`'s if given.
fn open_in_the_view(app: &mut LightcraftApp, photo: u64, person: Option<&str>) {
    let _ = app.run("library.filter", json!({"person": person}));
    let _ = app.run("library.select", json!({"ids": [photo], "active": photo}));
    let _ = app.run("view.detail", json!({}));
}

/// Open an unnamed face's photo from the People view: among the photos shown when that is a folder, an album…, which
/// stays shown for the way back, else in the photo's own folder.
pub(crate) fn open_unnamed(app: &mut LightcraftApp, photo: u64) {
    if narrowed(app) { open_in_the_view(app, photo, None) } else { open_in_its_folder(app, photo) }
}

/// Going to People from a photo opened there: show the photos it listed the faces of then, not the ones the photo opened
/// among.
pub(crate) fn put_back_shown(app: &mut LightcraftApp) {
    if let Some(from) = app.ui.person_opened_from.take() {
        from.put_back(app);
    }
}

/// A click on suggestion number `i` of `more`: select it or not, or with Shift every one from the last one clicked, where
/// it is now (the scan may have put new suggestions before it); if it is gone, a Shift-click selects as a click does.
fn select(app: &mut LightcraftApp, more: &[&Face], i: usize, shift: bool) {
    let Some(f) = more.get(i) else { return };
    app.ui.confirmed_selected.clear();
    let anchor = app.ui.more_anchor.filter(|_| shift).and_then(|k| more.iter().position(|g| (g.photo, g.index) == k));
    let selected = &mut app.ui.more_selected.1;
    match anchor {
        Some(a) => selected.extend(more.get(a.min(i)..=a.max(i)).unwrap_or_default().iter().map(|f| (f.photo, f.index))),
        None => {
            if !selected.remove(&(f.photo, f.index)) {
                selected.insert((f.photo, f.index));
            }
            app.ui.more_anchor = Some((f.photo, f.index));
        }
    }
}

/// A button of the page, registered as `id` (measurement must not publish automation targets). Whether it was clicked.
fn button(ui: &mut egui::Ui, label: impl Into<String>, id: &'static str, tip: impl Into<String>) -> bool {
    show_button(ui, Button::new(label.into()), id, tip)
}

/// A [`button`] of the page's header, flat as the filter bar's are.
fn flat_button(ui: &mut egui::Ui, label: impl Into<String>, id: &'static str, tip: impl Into<String>) -> bool {
    show_button(ui, Button::new(label.into()).variant(Variant::GHOST).size(ControlSize::Sm), id, tip)
}

fn show_button(ui: &mut egui::Ui, button: Button<'_>, id: &'static str, tip: impl Into<String>) -> bool {
    let (tip, real) = (tip.into(), host::live(ui));
    let mut b = button.id_salt(id);
    if !tip.is_empty() {
        b = b.tooltip(tip);
    }
    let b = b.show(ui);
    if real {
        register_response(id, b.response.rect, &b.response);
    }
    real && b.clicked()
}

/// The list of where the page's faces are from: the photos the view shows (`here`) or the whole library, a flat
/// dropdown as the filter bar's. The one picked: whether it is the whole library.
fn faces_from(ui: &mut egui::Ui, here: &str, everywhere: bool) -> Option<bool> {
    let all = crate::i18n::tr("All Photos");
    let face = Button::new(if everywhere { all } else { here }.to_owned())
        .id_salt("person:faces-from")
        .variant(Variant::GHOST)
        .size(ControlSize::Sm)
        .trailing_icon(DisclosureGlyph::dropdown())
        .tooltip(crate::i18n::tr("Show their faces in the photos of this view, or in the whole library"))
        .show(ui)
        .response;
    if !host::live(ui) {
        return None;
    }
    register_response("dropdown:personFaces", face.rect, &face);
    let mut picked = None;
    // not a value menu: the one shown has a check mark
    Menu::new(crate::i18n::tr("Faces from")).id_salt("person:faces-from-menu").opened_by(&face, Trigger::Click).show(ui, |ui, _| {
        for (label, key, value) in [(here, "here", false), (all, "everywhere", true)] {
            let row = MenuItem::new(label.replace('&', "&&")).id_salt(key).entry_checked(value == everywhere);
            let row = if value == everywhere { row.default_stop() } else { row };
            let out = row.show(ui);
            if host::live(ui) {
                register_response(format!("personFaces:{key}"), out.response.rect, &out.response);
                if out.ran {
                    picked = Some(value);
                }
            }
        }
    });
    picked.filter(|_| ui.is_enabled())
}

/// The bar shown while confirmed faces are selected: how many, "Not {name}" (takes the name off them as one undo step
/// and keeps them out of this person's suggestions for the session) and Clear. Whether it was shown.
fn confirmed_bar(app: &mut LightcraftApp, ui: &mut egui::Ui, name: &str, confirmed: &[Face]) -> bool {
    let selected: Vec<(u64, usize)> = confirmed.iter().map(|f| (f.photo, f.index)).filter(|k| app.ui.confirmed_selected.contains(k)).collect();
    if selected.is_empty() {
        return false;
    }
    let t = Tokens::get(ui.ctx());
    let n = selected.len();
    let (mut remove, mut clear) = (false, false);
    ui.horizontal(|ui| {
        ui.set_height(bar_height(ui));
        ui.add_space(PAD - 4.0);
        let count =
            if n == 1 { crate::i18n::tr("1 face selected").to_string() } else { crate::i18n::tr_format!("{count} faces selected", count = n) };
        ui.label(RichText::new(count).color(t.text));
        let tip = crate::i18n::tr_format!("Take the name {name} off these faces; they are not suggested as {name} again this session", name = name);
        remove = button(ui, crate::i18n::tr_format!("Not {name}", name = name), "person:notPerson", tip);
        clear = button(ui, crate::i18n::tr("Clear"), "person:clearSelected", "");
    });
    ui.add_space(4.0);
    if remove {
        let faces: Vec<Value> = selected.iter().map(|(photo, index)| json!({"photo": photo, "index": index})).collect();
        if let Err(error) = app.run("faces.nameFaces", json!({"faces": faces, "name": null})) {
            app.toast(ui.ctx(), error);
            return true;
        }
        for f in confirmed.iter().filter(|f| selected.contains(&(f.photo, f.index))) {
            hide_face(&mut app.ui, name, f);
        }
    } else if !clear {
        return true;
    }
    app.ui.confirmed_selected.clear();
    app.ui.confirmed_anchor = None;
    true
}

/// Where the selection's check of a face tile `r` goes: its top left, the size of ✓✓ at its top right.
pub(crate) fn check_rect(r: Rect) -> Rect {
    Rect::from_center_size(pos2(r.left() + 14.0, r.top() + 14.0), vec2(20.0, 20.0))
}

/// The backing of a check (✓ or ✓✓) on a face: blue when it is selected or in use (`on`), dark otherwise.
pub(crate) fn check_backing(t: &Tokens, on: bool) -> Color32 {
    if on { t.photo_accent_fill } else { t.shade(220) }
}

/// The selection's check at the top left of a face tile `r`, styled as ✓✓: blue on a selected face, or under the
/// pointer (`on`); dark on a face under the pointer, to show what a click does.
pub(crate) fn selection_check(p: &egui::Painter, t: &Tokens, r: Rect, on: bool) {
    let c = check_rect(r).center();
    p.circle_filled(c, 10.0, check_backing(t, on));
    p.line_segment([pos2(c.x - 4.5, c.y), pos2(c.x - 1.0, c.y + 3.5)], Stroke::new(2.0, t.photo_mark));
    p.line_segment([pos2(c.x - 1.0, c.y + 3.5), pos2(c.x + 5.0, c.y - 4.0)], Stroke::new(2.0, t.photo_mark));
}

/// Whether the pointer is on the selection's check of a face tile `r` that is hovered (`resp`).
pub(crate) fn pointing_at_check(ui: &egui::Ui, resp: &egui::Response, r: Rect) -> bool {
    resp.hovered() && ui.input(|i| i.pointer.hover_pos()).is_some_and(|at| check_rect(r).contains(at))
}

/// The height of the bar above the faces, the same with or without buttons in it.
pub(crate) fn bar_height(ui: &egui::Ui) -> f32 {
    craft::ui::style::StyleCx::with_root(ui.ctx(), |cx| cx.button_height()).max(ui.spacing().interact_size.y)
}

/// A double click on confirmed face `key` opens it: put back the selection its first click changed.
fn undo_first_confirmed_click(app: &mut LightcraftApp, key: (u64, usize)) {
    if let Some((clicked, selected, anchor)) = app.ui.confirmed_before_click.take()
        && clicked == key
    {
        app.ui.confirmed_selected = selected;
        app.ui.confirmed_anchor = anchor;
    }
}

/// A double click on suggestion `key` opens it: put back the selection its first click changed.
fn undo_first_click(app: &mut LightcraftApp, key: (u64, usize)) {
    if let Some((clicked, selected, anchor)) = app.ui.more_before_click.take()
        && clicked == key
    {
        app.ui.more_selected.1 = selected;
        app.ui.more_anchor = anchor;
    }
}

/// The bar shown while suggestions are selected: how many, Confirm (one undo step), Hide and Clear.
fn selection_bar(app: &mut LightcraftApp, ui: &mut egui::Ui, name: &str, more: &[&Face], any: bool) {
    let selected: Vec<(u64, usize)> = more.iter().map(|f| (f.photo, f.index)).filter(|k| app.ui.more_selected.1.contains(k)).collect();
    // the row is there while there are faces to select, selected or not, so the faces don't move when the first is selected
    // (and a double click's second click lands on the face its first one did)
    if selected.is_empty() {
        if any || !app.ui.more_selected.1.is_empty() {
            ui.horizontal(|ui| ui.set_height(bar_height(ui)));
            ui.add_space(4.0);
        }
        return;
    }
    let t = Tokens::get(ui.ctx());
    let n = selected.len();
    let (mut confirm, mut hide, mut clear) = (false, false, false);
    ui.horizontal(|ui| {
        ui.set_height(bar_height(ui));
        ui.add_space(PAD - 4.0);
        let count =
            if n == 1 { crate::i18n::tr("1 face selected").to_string() } else { crate::i18n::tr_format!("{count} faces selected", count = n) };
        ui.label(RichText::new(count).color(t.text));
        let label = if n == 1 {
            crate::i18n::tr_format!("Confirm as {name}", name = name)
        } else {
            crate::i18n::tr_format!("Confirm {count} as {name}", count = n, name = name)
        };
        confirm = button(ui, label, "person:confirmSelected", "");
        hide = button(ui, crate::i18n::tr("Hide"), "person:hideSelected", crate::i18n::tr("Hide these suggestions for this session"));
        clear = button(ui, crate::i18n::tr("Clear"), "person:clearSelected", "");
    });
    ui.add_space(4.0);
    if confirm {
        let faces: Vec<Value> = selected.iter().map(|(photo, index)| json!({"photo": photo, "index": index})).collect();
        if let Err(error) = app.run("faces.nameFaces", json!({"faces": faces, "name": name})) {
            app.toast(ui.ctx(), error);
            return;
        }
    } else if hide {
        for f in more.iter().filter(|f| selected.contains(&(f.photo, f.index))) {
            hide_face(&mut app.ui, name, f);
        }
    } else if clear {
        app.ui.more_selected.1.clear();
    } else {
        return;
    }
    // (one selected and not listed yet, while the suggestions are matched again, stays selected)
    app.ui.more_selected.1.retain(|k| !selected.contains(k));
    app.ui.more_anchor = None;
}

pub fn show(app: &mut LightcraftApp, ui: &mut egui::Ui, name: &str) {
    let t = Tokens::get(ui.ctx());
    let now = ui.input(|i| i.time);
    // All Photos was chosen for another folder: this one starts on its own faces, and so does that one when shown again
    if app.ui.person_everywhere.is_some() && app.ui.person_everywhere != Some(crate::caches::people_place(&app.session)) {
        app.ui.person_everywhere = None;
    }
    let page = page_for(app, name, now);
    if page.updating {
        ui.ctx().request_repaint();
    }
    let shown_name = if page.name.is_empty() { name.to_string() } else { page.name.clone() };
    let gap = craft::ui::runtime::env::Env::of(ui).tokens.space.gap;
    ui.add_space(gap.item);
    ui.horizontal(|ui| {
        ui.add_space(PAD - 4.0);
        let back = Button::new(crate::i18n::tr("People"))
            .id_salt("person:back")
            .variant(Variant::GHOST)
            .size(ControlSize::Sm)
            .icon(IconSpec::glyph(&host::IconGlyph(crate::icons::Icon::ChevronLeft)))
            .show(ui);
        // Measurement must not publish automation targets or dispatch page actions.
        if host::live(ui) {
            register_response("person:back", back.response.rect, &back.response);
            if back.clicked() {
                let _ = app.run("view.people", json!({}));
            }
        }
        ui.label(RichText::new(&shown_name).font(Tokens::role(ui, TypeRole::Heading)).color(t.text));
        ui.add_space(6.0);
        let count = if page.total == 1 { "1 face".to_string() } else { format!("{} faces", page.total) };
        let narrowed_view = narrowed(app);
        ui.label(RichText::new(if narrowed_view { format!("{count}  ·") } else { count }).color(t.text_dim));
        // the folder, album… shown, or all of theirs
        if narrowed_view {
            let everywhere = scope(app).is_none();
            let here = if app.session.people_follow_source() {
                super::people::fit(ui.painter(), &crate::i18n::source_title(&app.session), Tokens::role(ui, TypeRole::Body), 200.0)
            } else {
                crate::i18n::tr("Filtered photos").to_string()
            };
            if let Some(all) = faces_from(ui, &here, everywhere)
                && everywhere != all
            {
                let _ = app.run("view.person", json!({"name": shown_name, "everywhere": all}));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(PAD - 4.0);
            if flat_button(ui, crate::i18n::tr("Show photos"), "person:photos", crate::i18n::tr("Their photos in the grid")) {
                // the photos the page is about: the whole library's when it shows those
                let everywhere = narrowed(app) && scope(app).is_none();
                let _ = app.run("view.personPhotos", json!({"name": shown_name, "everywhere": everywhere}));
            }
            if flat_button(ui, crate::i18n::tr("Rename Person…"), "person:rename", "") {
                super::people::open_rename(app, &shown_name);
            }
            // past their own faces, which can run to hundreds, to the ones that look like them
            if !page.more.is_empty() {
                let tip = crate::i18n::tr("The faces that look like them, below theirs");
                if flat_button(ui, crate::i18n::tr("Go to Suggestions"), "person:jumpMore", tip) {
                    app.ui.person_jump_more = true;
                }
            }
        });
    });
    ui.add_space(gap.stack);
    if page.total == 0 && page.in_library > 0 && page.more.is_empty() {
        super::empty_message(
            ui,
            ui.available_rect_before_wrap(),
            "No faces of this person in these photos",
            "Choose All Photos above to see all of theirs",
        );
        app.ui.person_jump_more = false;
        return;
    }
    if page.total == 0 && page.in_library == 0 {
        super::empty_message(
            ui,
            ui.available_rect_before_wrap(),
            "No faces by that name",
            "They may have been renamed or removed. Go back to People",
        );
        // nowhere to go to: not kept for another page
        app.ui.person_jump_more = false;
        return;
    }
    let more: Vec<&Face> = page.more.iter().filter(|f| !hidden(&app.ui, name, f)).collect();
    // a selection belongs to one page, and only to faces still suggested (or confirmed) on it
    if app.ui.more_selected.0 != name {
        app.ui.more_selected = (name.to_string(), Default::default());
        app.ui.more_anchor = None;
        app.ui.confirmed_selected.clear();
        app.ui.confirmed_anchor = None;
    }
    if !page.updating {
        let still: std::collections::HashSet<(u64, usize)> = more.iter().map(|f| (f.photo, f.index)).collect();
        app.ui.more_selected.1.retain(|k| still.contains(k));
    }
    let confirmed: std::collections::HashSet<(u64, usize)> = page.confirmed.iter().map(|f| (f.photo, f.index)).collect();
    app.ui.confirmed_selected.retain(|k| confirmed.contains(k));
    // one row for either bar (the two selections are never made together), kept while there are faces to select
    if !confirmed_bar(app, ui, &shown_name, &page.confirmed) {
        selection_bar(app, ui, &shown_name, &more, !more.is_empty() || !page.confirmed.is_empty());
    }
    // what the "More" section says when it has no faces to show
    let recognising = app.caches.faces_active || page.ready;
    // with a model installed the button switches recognition on; without one it opens Settings ▸ Faces
    let step = if recognising { super::faces::Setup::Running } else { super::faces::setup(app, ui.ctx()) };
    let note: Option<String> = if step == super::faces::Setup::TurnOn {
        Some(format!("Face recognition is off. Turn it on to find more photos of {shown_name}."))
    } else if !recognising {
        Some(format!("Face recognition needs a model, in Settings, to find more photos of {shown_name}."))
    } else if page.updating {
        Some(format!("{}  {} / {}", crate::i18n::tr("Finding faces"), page.matching.0, page.matching.1))
    } else if more.is_empty() && page.pending > 0 {
        Some(format!("Looking through your photos… {} left", page.pending))
    } else if more.is_empty() {
        Some(format!("No other faces look like {shown_name} yet. Faces appear here as your photos are scanned."))
    } else {
        None
    };
    let ppp = ui.ctx().pixels_per_point();
    let edge = super::people::tile_edge(app.ui.thumb_size);
    let mut hit: Option<(Hit, Face)> = None;
    // one per person, apart from the overview's: going back to either finds it where it was left
    egui::ScrollArea::vertical().id_salt(("person-scroll", name.to_lowercase())).auto_shrink(false).show_viewport(ui, |ui, viewport| {
        let width = ui.available_width();
        let cols = super::people::columns(width, edge);
        let row_h = edge + super::people::TILE_GAP;
        let confirmed_rows = page.confirmed.len().div_ceil(cols);
        let more_rows = more.len().div_ceil(cols);
        let more_top = PAD + confirmed_rows as f32 * row_h + 12.0;
        let total_h = more_top + SECTION_H + more_rows as f32 * row_h + PAD;
        let (area, _) = ui.allocate_exact_size(vec2(width, total_h), Sense::hover());
        if std::mem::take(&mut app.ui.person_jump_more) {
            let target = Rect::from_min_size(pos2(area.left(), area.top() + more_top), vec2(width, SECTION_H));
            ui.scroll_to_rect(target, Some(egui::Align::TOP));
        }
        let visible = |top: f32, rows: usize| {
            let first = ((viewport.top() - top) / row_h).floor().max(0.0) as usize;
            let last = (((viewport.bottom() - top) / row_h).ceil().max(0.0) as usize).min(rows);
            first..last
        };
        let mut shown = 0;
        for row in visible(PAD, confirmed_rows) {
            for col in 0..cols {
                let Some(f) = page.confirmed.get(row * cols + col) else { break };
                shown += 1;
                let min = area.min + vec2(PAD + col as f32 * (edge + super::people::TILE_GAP), PAD + row as f32 * row_h);
                let spec = TileSpec {
                    r: Rect::from_min_size(min, vec2(edge, edge)),
                    f,
                    ppp,
                    more: false,
                    name: &shown_name,
                    above_count: 0,
                    preview: false,
                    all_selected: false,
                };
                match tile(app, ui, &spec) {
                    Hit::Open { double } => {
                        // looking at a face doesn't change what is selected: undo what the double click's first click did
                        if double {
                            undo_first_confirmed_click(app, (f.photo, f.index));
                        }
                        hit = Some((Hit::Open { double: false }, f.clone()))
                    }
                    Hit::Select { shift } => {
                        app.ui.confirmed_before_click = Some(((f.photo, f.index), app.ui.confirmed_selected.clone(), app.ui.confirmed_anchor));
                        select_confirmed(app, &page.confirmed, row * cols + col, shift)
                    }
                    _ => {}
                }
            }
        }
        // the "More" section
        let heading = pos2(area.left() + PAD, area.top() + more_top + 14.0);
        let title = ui.painter().text(heading, Align2::LEFT_CENTER, "More", Tokens::role(ui, TypeRole::Heading), t.text);
        let sub = match &note {
            Some(n) => n.clone(),
            None => crate::i18n::tr_format!(
                "Faces that look like {name}. Click to select, then Confirm or Hide; double-click to see the photo.",
                name = shown_name
            ),
        };
        ui.painter().text(
            pos2(area.left() + PAD, area.top() + more_top + 36.0),
            Align2::LEFT_CENTER,
            sub,
            Tokens::role(ui, TypeRole::Body),
            t.text_dim,
        );
        if !recognising {
            // beside the heading, above the line of text (which can be long)
            let r = Rect::from_min_size(pos2(title.right() + 14.0, heading.y - 12.0), vec2(120.0, 24.0));
            let label = if step == super::faces::Setup::TurnOn { "Turn on" } else { "Open Settings" };
            let b = Button::new(label).id_salt("faces:setup").variant(Variant::GHOST).show_at(ui, r);
            if host::live(ui) {
                register_response("faces:setup", r, &b.response);
                if b.clicked() {
                    if step == super::faces::Setup::TurnOn {
                        super::faces::take_step(app, ui.ctx(), step);
                    } else {
                        let _ = app.run("app.settings", json!({"tab": "faces"}));
                    }
                }
            }
        }
        let grid_top = more_top + SECTION_H;
        // the ✓✓ under the pointer (or focus) last frame: every face it would select shows it too
        let preview = app.ui.more_above_hover.take();
        for row in visible(grid_top, more_rows) {
            for col in 0..cols {
                let Some(f) = more.get(row * cols + col) else { break };
                shown += 1;
                let min = area.min + vec2(PAD + col as f32 * (edge + super::people::TILE_GAP), grid_top + row as f32 * row_h);
                let above_count = more.iter().filter(|candidate| candidate.score >= f.score).count();
                let spec = TileSpec {
                    r: Rect::from_min_size(min, vec2(edge, edge)),
                    f,
                    ppp,
                    more: true,
                    name: &shown_name,
                    above_count,
                    preview: preview.is_some_and(|s| f.score >= s),
                    all_selected: all_above_selected(app, name, &more, f.score),
                };
                match tile(app, ui, &spec) {
                    Hit::Open { double } => {
                        // looking at a face doesn't change what is selected: undo what the double click's first click did
                        if double {
                            undo_first_click(app, (f.photo, f.index));
                        }
                        hit = Some((Hit::OpenMore, (*f).clone()))
                    }
                    Hit::Select { shift } => {
                        app.ui.more_before_click = Some(((f.photo, f.index), app.ui.more_selected.1.clone(), app.ui.more_anchor));
                        select(app, &more, row * cols + col, shift);
                    }
                    Hit::SelectAbove => hit = Some((Hit::SelectAbove, (*f).clone())),
                    _ => {}
                }
            }
        }
        // the faces drawn before the one under the pointer learn of it next frame
        if app.ui.more_above_hover != preview {
            ui.ctx().request_repaint();
        }
        // the picture cache keeps every face on screen
        app.renderer.want_variants(shown);
    });
    if let Some((what, f)) = hit {
        match what {
            Hit::Open { .. } | Hit::OpenMore => {
                let before = Shown::of(app);
                // the loupe's neighbours are not the folder or album shown last: a suggested face shows in its own
                // folder, as Show in Folders does; one of the person's in their photos
                if scope(app).is_some() {
                    // a face of the folder, album… shown: it stays shown, and coming back finds the page as it was
                    open_in_the_view(app, f.photo, (!matches!(what, Hit::OpenMore)).then_some(shown_name.as_str()));
                } else if matches!(what, Hit::OpenMore) {
                    open_in_its_folder(app, f.photo);
                } else {
                    let _ = app.run("library.clearFilter", json!({}));
                    let _ = app.run("library.source", json!({"kind": "all"}));
                    let _ = app.run("library.filter", json!({"person": shown_name}));
                    let _ = app.run("library.select", json!({"ids": [f.photo], "active": f.photo}));
                    let _ = app.run("view.detail", json!({}));
                }
                // Escape comes back to this page; the People button to everyone, with this person next to its title
                // (under the name it was opened with, which the selection is kept under too)
                app.ui.person_from = Some((Some(name.to_string()), f.photo));
                app.ui.person_opened_from = Some(OpenedFrom::now(app, before));
                app.ui.last_person = Some(shown_name.clone());
                app.ui.person_page = None;
            }
            // the selection is kept under the name the page was opened with, which may be spelled unlike the shown one
            Hit::SelectAbove => select_above(app, name, &more, f.score),
            Hit::Select { .. } | Hit::Nothing => {}
        }
    }
}

/// What one face tile shows.
struct TileSpec<'a> {
    /// where it is drawn
    r: Rect,
    f: &'a Face,
    /// pixels per point, for the size of the face picture
    ppp: f32,
    /// a "More" tile (a face that looks like the person) rather than a confirmed one
    more: bool,
    /// the person's name
    name: &'a str,
    /// how many shown faces look at least as much like the person (for a "More" tile)
    above_count: usize,
    /// the ✓✓ under the pointer would select this face too: show it here as well
    preview: bool,
    /// this face's ✓✓ would unselect: it and every one before it are selected
    all_selected: bool,
}

/// One face tile. As in the photo grids, a double click (or Return) opens its photo and a click (or Space) selects it; a
/// "More" tile also has ✓✓, shown on hover or keyboard focus and reached by Tab after the tile, which selects it and
/// every one before it.
fn tile(app: &mut LightcraftApp, ui: &mut egui::Ui, spec: &TileSpec) -> Hit {
    let TileSpec { r, f, ppp, more, name, above_count, preview, all_selected } = *spec;
    let t = Tokens::get(ui.ctx());
    let salt = if more { "more-face" } else { "person-face" };
    let key = (f.photo, f.index);
    let selected = if more { app.ui.more_selected.1.contains(&key) } else { app.ui.confirmed_selected.contains(&key) };
    let tip = if more {
        crate::i18n::tr_format!(
            "Looks like {name} (similarity {score}). Click to select, double-click to open this photo.",
            name = name,
            score = format!("{:.2}", f.score)
        )
    } else {
        crate::i18n::tr_format!("{name} — click to select, double-click to open this photo", name = name)
    };
    // the targets paint their focus rings as they are shown: the picture goes under them (see `HitArea::face_under_ring`)
    let under = craft::ui::primitives::PaintSlot::reserve(ui.painter());
    let resp = host::target(ui, (salt, f.photo, f.index), r, host::Target::new(name).tooltip(tip).selected(selected).own_return());
    let real = host::live(ui);
    if real {
        register_response(format!("{salt}:{}:{}", f.photo, f.index), r, &resp);
    }
    // ✓✓ at the top right, added after the tile so it wins there and Tab reaches it next; the top left shows the
    // selection's check, as on the unnamed faces
    let above_rect = Rect::from_min_size(pos2(r.right() - 24.0, r.top() + 4.0), vec2(20.0, 20.0));
    let above_resp = more.then(|| {
        let (label, tip) = if above_count == 1 {
            // the first one: ✓✓ covers that face only
            let label = crate::i18n::tr(if all_selected { "Unselect this face" } else { "Select this face" });
            (label.to_string(), format!("{label}. {}", crate::i18n::tr("Press A.")))
        } else if all_selected {
            (
                crate::i18n::tr_format!("Unselect this and all before it ({count} faces)", count = above_count),
                crate::i18n::tr_format!("Unselect this and all before it: {count} faces. Press A.", count = above_count),
            )
        } else {
            (
                crate::i18n::tr_format!("Select this and all before it ({count} faces)", count = above_count),
                crate::i18n::tr_format!(
                    "Select this and all before it: {count} faces (this face and every shown face with equal or higher similarity), to confirm or hide together. Press A.",
                    count = above_count
                ),
            )
        };
        let b = host::target(ui, ("more-face-above", f.photo, f.index), above_rect, host::Target::new(label).tooltip(tip));
        if real {
            register_response(format!("more-face-above:{}:{}", f.photo, f.index), above_rect, &b);
        }
        b
    });
    // the ✓✓ in use: every face it would select (or unselect) shows it from the next frame on
    let aiming = above_resp.as_ref().is_some_and(|b| b.hovered() || b.has_focus());
    if aiming {
        app.ui.more_above_hover = Some(f.score);
    }
    let hovered = resp.hovered() || above_resp.as_ref().is_some_and(|b| b.hovered());
    let focused = resp.has_focus() || above_resp.as_ref().is_some_and(|b| b.has_focus());
    let after = craft::ui::primitives::PaintSlot::reserve(ui.painter());
    let p = ui.painter();
    p.rect_filled(r, 3.0, t.canvas);
    if let Some(job) = app.session.face_job(lightcraft_catalog::PhotoId(f.photo), f.rect, (r.width() * ppp).ceil() as usize)
        && let Some(tex) = app.renderer.variant(job)
    {
        p.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    if selected {
        p.rect_filled(r, 3.0, t.photo_accent_fill.gamma_multiply_u8(55));
        p.rect_stroke(r, 3.0, Stroke::new(2.0, t.photo_accent), StrokeKind::Inside);
        selection_check(p, &t, r, true);
    } else if hovered || focused {
        p.rect_stroke(r, 3.0, Stroke::new(1.5, t.photo_mark), StrokeKind::Outside);
        // what a click does: the selection's check, dark, and blue while the pointer is on it, as ✓✓ (not while ✓✓ is
        // in use: that one selects more)
        if !aiming {
            selection_check(p, &t, r, pointing_at_check(ui, &resp, r));
        }
    }
    if more && (hovered || focused || preview) {
        // ✓✓: this face and every one before it (they come in order of similarity, so before it in the grid, above or
        // to the left). The one in use and those of the faces it covers are blue, so the batch shows before the click
        let backing = check_backing(&t, aiming || preview);
        p.circle_filled(above_rect.center(), above_rect.width() / 2.0, backing);
        let ac = above_rect.center();
        let stroke = Stroke::new(1.8, t.photo_mark);
        for dx in [-2.5, 2.0] {
            let tick = [pos2(ac.x + dx - 4.0, ac.y), pos2(ac.x + dx - 1.2, ac.y + 3.0), pos2(ac.x + dx + 4.0, ac.y - 3.0)];
            p.line_segment([tick[0], tick[1]], stroke);
            p.line_segment([tick[1], tick[2]], stroke);
        }
    }
    under.extend(ui.ctx(), after.take_after(ui.ctx()));
    // Return on the focused tile opens it, as a double click does; Space (a click) selects
    let returned = resp.returned();
    if above_resp.as_ref().is_some_and(|x| x.clicked()) {
        Hit::SelectAbove
    } else if resp.double_clicked() || returned {
        Hit::Open { double: !returned }
    } else if resp.clicked() {
        Hit::Select { shift: ui.input(|i| i.modifiers.shift) }
    } else {
        Hit::Nothing
    }
}

#[cfg(test)]
#[path = "tests_named_person_actions.rs"]
mod named_person_actions_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_above_uses_score_including_later_ties_and_only_visible_faces() {
        let face = |photo, score| Face { photo, index: 0, rect: lightcraft_geom::Rect { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 }, score };
        // The tie is deliberately after a lower-score tile: an index slice would miss it.
        let candidates = [face(1, 0.95), face(2, 0.80), face(3, 0.70), face(4, 0.80), face(5, 0.60)];
        let dismissed = (2_u64, 0_usize);
        let shown: Vec<&Face> = candidates.iter().filter(|f| (f.photo, f.index) != dismissed).collect();
        assert_eq!(at_or_above(&shown, 0.80), vec![(1, 0), (4, 0)], "the dismissed face is excluded and the late tie included");
        assert_eq!(at_or_above(&shown, 0.95), vec![(1, 0)], "the highest choice names only itself");
        assert_eq!(at_or_above(&shown, 0.60), vec![(1, 0), (3, 0), (4, 0), (5, 0)], "the lowest choice names the full displayed range");
    }

    #[test]
    fn a_suggestion_replaced_at_the_same_number_is_no_longer_selected() {
        let at = |x0| lightcraft_geom::Rect { x0, y0: 0.2, x1: x0 + 0.2, y1: 0.5 };
        let page = |second: f64| PersonPage {
            more: vec![Face { photo: 1, index: 0, rect: at(0.1), score: 0.9 }, Face { photo: 2, index: 0, rect: at(second), score: 0.8 }],
            ..Default::default()
        };
        let (before, after) = (page(0.1), page(0.6));
        let mut ui = crate::state::UiState::default();
        let both: std::collections::HashSet<_> = [(1, 0), (2, 0)].into();
        ui.more_selected = ("Jane Doe".into(), both.clone());
        ui.more_anchor = Some((2, 0));
        ui.more_before_click = Some(((2, 0), both.clone(), Some((2, 0))));
        forget_replaced(&mut ui, "Jane Doe", Some(&before), &before);
        assert_eq!(ui.more_selected.1, both, "an unchanged page keeps the selection");
        forget_replaced(&mut ui, "Jane Doe", Some(&before), &after);
        let kept: std::collections::HashSet<_> = [(1, 0)].into();
        assert_eq!(ui.more_selected.1, kept, "the face whose box moved is another face, and not selected");
        assert_eq!(ui.more_anchor, None, "nor where a Shift-click range starts");
        assert_eq!(ui.more_before_click.as_ref().map(|b| (&b.1, b.2)), Some((&kept, None)), "nor brought back by a double click");
    }

    /// The suggestions are matched again in steps (after a face is named, say), and the first answers may list none.
    #[test]
    fn a_selection_waits_for_suggestions_that_are_being_matched_again() {
        let at = |x0| lightcraft_geom::Rect { x0, y0: 0.2, x1: x0 + 0.2, y1: 0.5 };
        let face = |photo, x0| Face { photo, index: 0, rect: at(x0), score: 0.9 };
        let page = |more: Vec<Face>, updating| PersonPage { more, updating, ..Default::default() };
        let before = page(vec![face(1, 0.1), face(2, 0.1), face(3, 0.1)], false);
        let (none, one) = (page(vec![], true), page(vec![face(1, 0.1)], true));
        // 2 is another face now, and 3 no longer looks like them
        let after = page(vec![face(1, 0.1), face(2, 0.6)], false);
        let mut ui = crate::state::UiState::default();
        let all: std::collections::HashSet<_> = [(1, 0), (2, 0), (3, 0)].into();
        ui.more_selected = ("Jane Doe".into(), all.clone());
        forget_replaced(&mut ui, "Jane Doe", Some(&before), &none);
        forget_replaced(&mut ui, "Jane Doe", Some(&none), &one);
        assert_eq!(ui.more_selected.1, all, "nothing is unselected while they come in");
        forget_replaced(&mut ui, "Jane Doe", Some(&one), &after);
        assert_eq!(ui.more_selected.1, [(1, 0)].into(), "then only the same faces still suggested are");
        assert!(ui.more_awaited.is_empty());
    }

    /// Removing a region gives the ones after it the number before theirs: what was hidden is the face, not the number.
    #[test]
    fn hide_stays_with_its_face_when_a_region_before_it_is_removed() {
        let at = |index, x0| Face { photo: 1, index, rect: lightcraft_geom::Rect { x0, y0: 0.2, x1: x0 + 0.2, y1: 0.5 }, score: 0.9 };
        let (first, second) = (at(0, 0.1), at(1, 0.6));
        let second_moved_up = at(0, 0.6);
        let mut ui = crate::state::UiState::default();
        hide_face(&mut ui, "Jane Doe", &first);
        assert!(hidden(&ui, "jane doe", &first) && !hidden(&ui, "Jane Doe", &second));
        assert!(!hidden(&ui, "John Roe", &first), "hidden from Jane only");
        assert!(!hidden(&ui, "Jane Doe", &second_moved_up), "the hidden face is gone, and the one with its number now shows");
        hide_face(&mut ui, "Jane Doe", &second);
        assert!(hidden(&ui, "Jane Doe", &second_moved_up), "a hidden face stays hidden under its new number");
        assert!(!hidden(&ui, "Jane Doe", &Face { photo: 2, ..first }), "and only in its photo");
    }

    #[test]
    fn the_engines_answer_becomes_a_page_and_odd_entries_are_left_out() {
        let v = json!({
            "name": "Jane Doe", "total": 2, "ready": true, "pendingPhotos": 7,
            "confirmed": [
                {"photo": 3, "index": 0, "rect": {"x0": 0.1, "y0": 0.2, "x1": 0.3, "y1": 0.5}},
                {"photo": 4, "index": 1},
                {"photo": "x", "index": 0, "rect": {"x0": 0.1, "y0": 0.2, "x1": 0.3, "y1": 0.5}},
            ],
            "more": [{"photo": 9, "index": 2, "score": 0.5, "rect": {"x0": 0.0, "y0": 0.0, "x1": 1.0, "y1": 1.0}}],
        });
        let page = parse(&v);
        assert_eq!((page.name.as_str(), page.total, page.ready, page.pending), ("Jane Doe", 2, true, 7));
        assert_eq!(page.confirmed.len(), 1, "a face without a box or a photo is dropped");
        assert_eq!((page.confirmed[0].photo, page.confirmed[0].index), (3, 0));
        assert_eq!((page.more.len(), page.more[0].score), (1, 0.5));
        // nothing, or nonsense, is an empty page and not a crash
        for bad in [Value::Null, json!([]), json!({"confirmed": "x", "more": 5, "total": -1})] {
            assert_eq!(parse(&bad), PersonPage::default(), "{bad}");
        }
    }
}
