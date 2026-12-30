//! The cookies: what servers set and what is added by hand, listed by domain in a dialog over
//! the window, as Postman's cookie manager lists them. They live in the engine's jar, which
//! every request shares, and are kept in `cookies.json` between runs.

use crate::app::{Workspace, run};
use crate::code_edit::{self, CodeEdit, Look, Syntax};
use crate::store;
use crate::theme;
use crate::ui::{self, Kind, Tone};
use crate::widgets::Input;
use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use rest_engine::Cookie;
use rest_engine::cookies::{address, domain_of};

/// The field a domain is typed in.
const DOMAIN: &str = "cookies:domain";

pub struct Dialog {
    /// The domains that were added and may hold no cookie yet: they are listed first.
    pub added: Vec<String>,
    pub editing: Option<Editing>,
    /// The text of the cookie that is edited, an attribute on each line.
    pub edit: CodeEdit,
}

/// The cookie whose text is in the field.
#[derive(Clone)]
pub struct Editing {
    pub domain: String,
    /// The cookie as it was; `None` for a new one.
    pub was: Option<Cookie>,
}

impl Workspace {
    /// Takes the cookies of the last run.
    pub fn load_cookies(&mut self) {
        self.clients.jar.load(store::cookies());
        self.cookies_saved = self.clients.jar.revision();
    }

    /// Writes the cookies to their file, if a server, a script or a hand changed them.
    pub fn save_cookies(&mut self) {
        let revision = self.clients.jar.revision();
        if revision != self.cookies_saved {
            self.cookies_saved = revision;
            store::save_cookies(&self.clients.jar.all());
        }
    }

    /// The host a tab's request goes to, and how many cookies it would carry. `None` while the
    /// address is not one yet: empty, or with a variable that has no value in its host.
    pub fn cookies_of_tab(&self, id: u64) -> Option<(String, usize)> {
        let tab = self.tabs.iter().find(|tab| tab.id == id).filter(|tab| tab.target.is_request())?;
        let raw = self.raw_text(&tab.key("url"));
        if raw.trim().is_empty() {
            return None;
        }
        let url = address(&self.scopes(tab.target.coll()).fill(&raw))?;
        Some((url.host_str()?.to_string(), self.clients.jar.for_url(&url).len()))
    }

    pub fn open_cookies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dropdown = None;
        self.palette = None;
        let mut dialog =
            Dialog { added: Vec::new(), editing: None, edit: CodeEdit::new("", Syntax::Plain, cx.focus_handle().tab_index(0).tab_stop(true)) };
        // The host of the request that is shown comes first: it is the one to add a cookie for.
        if let Some((host, _)) = self.tab().map(|tab| tab.id).and_then(|id| self.cookies_of_tab(id)) {
            dialog.added.push(host);
        }
        self.cookie_dialog = Some(dialog);
        self.set_text(DOMAIN, "", cx);
        self.focus_field(DOMAIN, window, cx);
        cx.notify();
    }

    fn close_cookies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cookie_dialog = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn add_cookie_domain(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let domain = domain_of(&self.text(DOMAIN));
        if domain.is_empty() || domain.contains(|c: char| c.is_whitespace() || matches!(c, '/' | ';' | '=' | '{')) {
            self.toast(Tone::Warning, "Type the domain the cookies are for, as api.example.com.", cx);
            return;
        }
        if let Some(dialog) = self.cookie_dialog.as_mut() {
            dialog.added.retain(|known| *known != domain);
            dialog.added.insert(0, domain.clone());
        }
        self.set_text(DOMAIN, "", cx);
        self.edit_cookie(domain, None, window, cx);
    }

    /// Puts a cookie's text into the field: the cookie as it is, or a new one to change.
    fn edit_cookie(&mut self, domain: String, was: Option<Cookie>, window: &mut Window, cx: &mut Context<Self>) {
        let text = match &was {
            Some(cookie) => cookie.text(),
            None => {
                let number = self.clients.jar.all().iter().filter(|cookie| cookie.domain == domain).count() + 1;
                Cookie {
                    name: format!("Cookie_{number}"),
                    value: "value".into(),
                    domain: domain.clone(),
                    path: "/".into(),
                    expires: Some(chrono::Utc::now().timestamp() + 365 * 24 * 3600),
                    host_only: true,
                    ..Default::default()
                }
                .text()
            }
        };
        if let Some(dialog) = self.cookie_dialog.as_mut() {
            // An attribute on each line: a long value does not push the rest out of sight.
            dialog.edit.set(&text.replace("; ", ";\n"));
            dialog.editing = Some(Editing { domain, was });
            window.focus(&dialog.edit.focus, cx);
        }
        cx.notify();
    }

    /// Keeps the cookie that is in the field, in place of the one it was.
    fn commit_cookie(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Editing { domain, was }) = self.cookie_dialog.as_ref().and_then(|dialog| dialog.editing.clone()) else { return };
        // The lines are one cookie: a line end says no more than a space does.
        let text = self.cookie_dialog.as_ref().map(|dialog| dialog.edit.text().replace(['\n', '\r'], " ")).unwrap_or_default();
        let Some(cookie) = Cookie::parse(text.trim(), &domain, "/") else {
            self.toast(Tone::Warning, "Write the cookie as  name=value; Path=/; Expires=Tue, 28 Dec 2027 21:53:43 GMT", cx);
            return;
        };
        if let Some(was) = &was {
            self.clients.jar.remove(&was.domain, &was.path, &was.name);
        }
        if cookie.expired() {
            self.toast(Tone::Warning, format!("The time of {} has passed: it is not kept.", cookie.name), cx);
        }
        self.clients.jar.set(cookie);
        self.save_cookies();
        if let Some(dialog) = self.cookie_dialog.as_mut() {
            dialog.editing = None;
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn remove_cookie(&mut self, cookie: &Cookie, cx: &mut Context<Self>) {
        self.clients.jar.remove(&cookie.domain, &cookie.path, &cookie.name);
        if let Some(dialog) = self.cookie_dialog.as_mut()
            && dialog.editing.as_ref().is_some_and(|editing| editing.was.as_ref() == Some(cookie))
        {
            dialog.editing = None;
        }
        self.save_cookies();
        cx.notify();
    }

    fn remove_cookie_domain(&mut self, domain: &str, cx: &mut Context<Self>) {
        self.clients.jar.remove_domain(domain);
        if let Some(dialog) = self.cookie_dialog.as_mut() {
            dialog.added.retain(|known| known != domain);
            if dialog.editing.as_ref().is_some_and(|editing| editing.domain == domain) {
                dialog.editing = None;
            }
        }
        self.save_cookies();
        cx.notify();
    }

    /// Forgets every cookie, of every domain.
    pub fn clear_cookies(&mut self, cx: &mut Context<Self>) {
        self.clients.jar.clear();
        if let Some(dialog) = self.cookie_dialog.as_mut() {
            dialog.editing = None;
        }
        self.save_cookies();
        self.toast(Tone::Success, "The cookies were forgotten.", cx);
    }
}

/// A text short enough for a tooltip: a token is cut.
fn brief(text: String) -> String {
    match text.char_indices().nth(240) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

/// The dialog, over the window.
pub fn overlay(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let dialog = this.cookie_dialog.as_ref()?;
    let t = this.theme;
    let editing = dialog.editing.clone();
    let all = this.clients.jar.all();
    // The domains that were added, then those the jar has, by name.
    let mut domains = dialog.added.clone();
    for cookie in &all {
        if !domains.contains(&cookie.domain) {
            domains.push(cookie.domain.clone());
        }
    }
    let (whole, tall): (f32, f32) = (window.viewport_size().width.into(), window.viewport_size().height.into());
    let width = (whole - 120.).clamp(480., 780.);
    let inner = width - 32.;

    let domain = this.input(
        DOMAIN,
        "Type a domain name: api.example.com",
        Input { width: Some(inner - 112.), mono: true, on_enter: Some(run(|this, window, cx| this.add_cookie_domain(window, cx))), ..Default::default() },
        window,
        cx,
    );
    let mut list = div().id("cookie-domains").flex().flex_col().gap(px(8.)).max_h(px((tall - 300.).max(160.))).overflow_y_scroll();
    if domains.is_empty() {
        list = list.child(
            div().py(px(18.)).text_size(px(theme::SMALL)).text_color(t.muted).child("No cookies yet. A server's Set-Cookie puts them here; so does a script's pm.cookies.jar().set(…), or a domain added above."),
        );
    }
    for name in domains {
        let cookies: Vec<&Cookie> = all.iter().filter(|cookie| cookie.domain == name).collect();
        let here = editing.as_ref().filter(|editing| editing.domain == name);
        let mut chips = div().flex().flex_wrap().items_center().gap(px(6.));
        for cookie in &cookies {
            let on = here.is_some_and(|editing| editing.was.as_ref() == Some(*cookie));
            let key = format!("{}|{}|{}", cookie.domain, cookie.path, cookie.name);
            let (opened, gone) = ((*cookie).clone(), (*cookie).clone());
            chips = chips.child(
                div()
                    .id(SharedString::from(format!("cookie-{key}")))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(5.))
                    .h(px(24.))
                    .pl(px(8.))
                    .pr(px(1.))
                    .rounded(px(theme::RADIUS))
                    .border_1()
                    .border_color(if on { t.border_focused } else { t.border })
                    .bg(if on { t.element_selected } else { t.element })
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.element_hover))
                    .font_family(theme::MONO)
                    .text_size(px(theme::SMALL))
                    .child(div().max_w(px(240.)).truncate().child(SharedString::from(cookie.name.clone())))
                    .when(cookie.path != "/", |d| d.child(div().max_w(px(160.)).truncate().text_color(t.placeholder).child(SharedString::from(cookie.path.clone()))))
                    .child(
                        ui::icon_button(SharedString::from(format!("cookie-x-{key}")), "x", "Delete the cookie", Tone::Neutral, &t).on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.remove_cookie(&gone, cx);
                            },
                        )),
                    )
                    .tooltip(ui::tip(brief(cookie.text())))
                    .on_click(cx.listener(move |this, _, window, cx| this.edit_cookie(opened.domain.clone(), Some(opened.clone()), window, cx))),
            );
        }
        let add_to = name.clone();
        chips = chips.child(
            ui::button(SharedString::from(format!("cookie-add-{name}")), "+ Add cookie", Kind::Ghost, &t)
                .on_click(cx.listener(move |this, _, window, cx| this.edit_cookie(add_to.clone(), None, window, cx))),
        );
        let editor = here.map(|editing| {
            let field = code_edit::view(
                "cookie-edit",
                |this| this.cookie_dialog.as_mut().map(|dialog| &mut dialog.edit),
                Look { placeholder: "name=value; Path=/; Expires=Tue, 28 Dec 2027 21:53:43 GMT; Secure; HttpOnly".into(), numbers: false, on_edit: None },
                window,
                cx,
                this,
            );
            let field = div().flex().flex_col().flex_none().h(px(132.)).rounded(px(theme::RADIUS)).border_1().border_color(t.border).bg(t.editor).py(px(4.)).child(field);
            div().flex().flex_col().gap(px(6.)).child(field).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().text_size(px(theme::TINY)).text_color(t.placeholder).child(
                        "One cookie, over as many lines as it takes: Path, Domain (for the hosts under it too), Expires or Max-Age, Secure, HttpOnly, SameSite. Without Expires it is kept until it is deleted.",
                    ))
                    .child(ui::button("cookie-cancel", "Cancel", Kind::Default, &t).on_click(cx.listener(|this, _, window, cx| this.escape(window, cx))))
                    .child(
                        ui::button("cookie-save", if editing.was.is_some() { "Save" } else { "Add" }, Kind::Primary, &t)
                            .on_click(cx.listener(|this, _, window, cx| this.commit_cookie(window, cx))),
                    ),
            )
        });
        let gone = name.clone();
        list = list.child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(8.))
                .p(px(10.))
                .rounded(px(theme::RADIUS))
                .border_1()
                .border_color(t.border_variant)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(name.clone())))
                        .child(div().flex_none().text_size(px(theme::SMALL)).text_color(t.muted).child(match cookies.len() {
                            0 => "no cookies".to_string(),
                            1 => "1 cookie".to_string(),
                            n => format!("{n} cookies"),
                        }))
                        .child(div().flex_1())
                        .child(
                            ui::icon_button(SharedString::from(format!("cookie-domain-x-{name}")), "x", "Delete the domain's cookies", Tone::Neutral, &t)
                                .on_click(cx.listener(move |this, _, _, cx| this.remove_cookie_domain(&gone, cx))),
                        ),
                )
                .child(chips)
                .children(editor),
        );
    }
    let any = !all.is_empty();
    Some(
        div()
            .id("cookies-scrim")
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(90.))
            .bg(t.scrim)
            .occlude()
            .on_click(cx.listener(|this, _, window, cx| this.close_cookies(window, cx)))
            .child(
                div()
                    .id("cookies")
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .w(px(width))
                    .h_auto()
                    .p(px(16.))
                    .rounded(px(theme::RADIUS_LARGE))
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.border)
                    .shadow_lg()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(div().text_size(px(theme::HEADLINE)).font_weight(FontWeight::SEMIBOLD).child("Cookies"))
                            .child(div().flex_1())
                            .child(
                                ui::icon_button("cookies-close", "x", "Close", Tone::Neutral, &t)
                                    .on_click(cx.listener(|this, _, window, cx| this.close_cookies(window, cx))),
                            ),
                    )
                    .child(
                        div().flex().items_center().gap(px(8.)).child(domain).child(
                            ui::button("cookie-add-domain", "Add domain", Kind::Default, &t)
                                .w(px(104.))
                                .on_click(cx.listener(|this, _, window, cx| this.add_cookie_domain(window, cx))),
                        ),
                    )
                    .child(list)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .pt(px(2.))
                            .child(div().flex_1().min_w_0().text_size(px(theme::TINY)).text_color(t.placeholder).child(
                                "Sent to their domain and path with every request, those of scripts too, unless the request has a Cookie header of its own. Kept in cookies.json.",
                            ))
                            .when(any, |d| {
                                d.child(
                                    ui::button("cookies-clear", "Clear all cookies", Kind::Ghost, &t)
                                        .on_click(cx.listener(|this, _, _, cx| this.clear_cookies(cx))),
                                )
                            }),
                    ),
            )
            .into_any_element(),
    )
}
