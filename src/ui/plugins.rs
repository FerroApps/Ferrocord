//! Plugins: the settings page (list, enable prompt, host-rendered plugin
//! settings) and the host-rendered message decorations. Plugins never draw:
//! everything here is built from their manifest and their decoration data.
//!
//! `page` is the "Plugins" category of the settings screen. Text and number
//! settings are bound to `Page::drafts`, filled when the page opens.

use crate::i18n::{tr, trf};
use iced::widget::{Space, button, column, container, row, text, text_input, toggler, tooltip};
use iced::{Alignment, Length, Padding};

use super::El;
use super::theme::{self, INTER_MEDIUM, INTER_SEMIBOLD};
use crate::app::plugins::PluginMsg;
use crate::app::{App, Message};
use crate::net::model::MessageId;
use crate::plugins::catalog::{self, Blocked};
use crate::plugins::manifest::{self, Manifest, Permission, SettingKind};
use crate::plugins::package::Found;
use crate::plugins::{Catalog, PendingInstall, Tab};
use crate::plugins::{Decoration, DecorationKind, abi::SettingValue};

fn pm(m: PluginMsg) -> Message {
    Message::Plugin(m)
}

/// The Plugins page: Installed / Browse tabs, or one of its confirmations
/// (enable, install, uninstall) in place of the list.
pub fn page(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    let title = text(tr("Plugins"))
        .size(t.metrics.font_l)
        .font(INTER_SEMIBOLD)
        .color(p.header_text);
    let page = &app.plugins.page;

    if let Some(pending) = &page.install {
        return column![title, install_prompt(app, pending)]
            .spacing(16)
            .into();
    }
    if let Some(id) = &page.uninstall
        && let Some(f) = app.plugins.scan.as_ref().and_then(|s| s.get(id))
    {
        return column![title, uninstall_prompt(app, f)].spacing(16).into();
    }
    if let Some(id) = &page.prompt
        && let Some(f) = app.plugins.scan.as_ref().and_then(|s| s.get(id))
    {
        return column![title, prompt(app, f)].spacing(16).into();
    }

    let tab = |label: &'static str, which: Tab| {
        button(text(label).size(t.metrics.font_m).color(p.header_text))
            .padding(Padding::from([4, 10]))
            .on_press(pm(PluginMsg::Tab(which)))
            .style(theme::tab_button(p, page.tab == which))
    };
    let tabs = row![
        tab(tr("Installed"), Tab::Installed),
        tab(tr("Browse"), Tab::Browse)
    ]
    .spacing(4);

    let mut col = column![title, tabs].spacing(14);
    if let Some((error, msg)) = &page.notice {
        col = col.push(text(msg.as_str()).size(t.metrics.font_s).color(if *error {
            p.danger
        } else {
            p.success
        }));
    }
    let body = match page.tab {
        Tab::Installed => installed(app),
        Tab::Browse => browse(app),
    };
    // The settings screen's content scrollable (fixed id) scrolls the page.
    col.push(body).into()
}

/// The Installed tab.
fn installed(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    let note = text(tr(
        "Plugins are third-party code that runs inside Ferrocord, sandboxed and limited to the permissions you grant. Only install plugins you trust. Plugins that automate your account (selfbots) break Discord's Terms of Service.",
    ))
    .size(t.metrics.font_s)
    .color(p.text_muted);

    let busy = app.plugins.page.busy.is_some();
    let mut tools = row![
        button(text(tr("Install from file…")).size(t.metrics.font_s))
            .padding(Padding::from([6, 12]))
            .on_press_maybe((app.plugins.dir.is_some() && !busy).then(|| pm(PluginMsg::PickFile)))
            .style(theme::primary_button(p)),
        button(text(tr("Open plugins folder")).size(t.metrics.font_s))
            .padding(Padding::from([6, 12]))
            .on_press_maybe(
                (app.plugins.dir.is_some() && !app.cfg.mock).then(|| pm(PluginMsg::OpenFolder))
            )
            .style(theme::secondary_button(p)),
        button(text(tr("Reload plugins")).size(t.metrics.font_s))
            .padding(Padding::from([6, 12]))
            .on_press_maybe(app.plugins.dir.is_some().then(|| pm(PluginMsg::Reload)))
            .style(theme::secondary_button(p)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if app.plugins.page.scanning {
        tools = tools.push(
            text(tr("Scanning…"))
                .size(t.metrics.font_s)
                .color(p.text_muted),
        );
    } else if busy {
        tools = tools.push(
            text(tr("Working…"))
                .size(t.metrics.font_s)
                .color(p.text_muted),
        );
    }

    let mut list = column![].spacing(10);
    match (&app.plugins.dir, &app.plugins.scan) {
        (None, _) => {
            list = list.push(
                text(tr("Plugins are unavailable (no configuration folder)."))
                    .size(t.metrics.font_m)
                    .color(p.text_muted),
            );
        }
        (Some(dir), scan) => {
            let found = scan.as_ref().map_or(&[][..], |s| s.found.as_slice());
            if found.is_empty() && !app.plugins.page.scanning {
                list = list.push(
                    text(trf(
                        tr("No plugins installed. Browse the community catalog, install a .ferroplug file, or put plugins in {folder}"),
                        &[("folder", &dir.display())],
                    ))
                    .size(t.metrics.font_m)
                    .color(p.text_muted),
                );
            }
            for f in found {
                list = list.push(card(app, f));
            }
            for b in scan.iter().flat_map(|s| s.broken.iter()) {
                let name = b
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                list = list.push(
                    container(
                        column![
                            text(name).size(t.metrics.font_m).color(p.text_normal),
                            text(b.error.clone()).size(t.metrics.font_s).color(p.danger),
                        ]
                        .spacing(2),
                    )
                    .padding(12)
                    .width(Length::Fill)
                    .style(theme::plugin_card(p)),
                );
            }
        }
    }
    let dropped = app.plugins.dropped_events();
    if dropped > 0 {
        list = list.push(
            text(trf(
                tr("{dropped} events were skipped because plugins were too slow."),
                &[("dropped", &dropped)],
            ))
            .size(t.metrics.font_s)
            .color(p.text_muted),
        );
    }
    column![note, tools, list].spacing(14).into()
}

/// The Browse tab: the community catalog.
fn browse(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    let page = &app.plugins.page;
    let note = text(tr(
        "Community plugins are made by other people, not by Ferrocord. They are listed after a review of their manifest, but only install plugins you trust: check the permissions and the source first.",
    ))
    .size(t.metrics.font_s)
    .color(p.text_muted);
    let loading = matches!(page.catalog, Catalog::Loading);
    let tools = row![
        text_input(tr("Search plugins"), &page.search)
            .on_input(|s| pm(PluginMsg::Search(s)))
            .size(t.metrics.font_s)
            .padding(6)
            .width(Length::Fill)
            .style(theme::input(p, p.bg_app)),
        button(text(tr("Refresh")).size(t.metrics.font_s))
            .padding(Padding::from([6, 12]))
            .on_press_maybe((!loading).then_some(pm(PluginMsg::RefreshCatalog)))
            .style(theme::secondary_button(p)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let muted = |s: String| -> El<'_> { text(s).size(t.metrics.font_m).color(p.text_muted).into() };
    let mut list = column![].spacing(10);
    match &page.catalog {
        Catalog::Idle | Catalog::Loading => {
            list = list.push(muted(tr("Loading the plugin catalog…").into()));
        }
        Catalog::Failed(e) => {
            list = list.push(
                text(trf(
                    tr("The plugin catalog could not be loaded: {error}"),
                    &[("error", e)],
                ))
                .size(t.metrics.font_m)
                .color(p.danger),
            );
        }
        Catalog::Ready(index) => {
            let mut any = false;
            for e in index.search(&page.search) {
                any = true;
                list = list.push(store_card(app, e));
            }
            if !any {
                list = list.push(muted(if index.entries.is_empty() {
                    tr("The catalog is empty.").into()
                } else {
                    tr("No plugin matches your search.").into()
                }));
            }
        }
    }
    column![note, tools, list].spacing(14).into()
}

/// Short names of permissions for cards.
fn permission_names(perms: &[Permission]) -> String {
    perms
        .iter()
        .map(|x| match x {
            Permission::ReadMessages => tr("read messages"),
            Permission::ReadPresence => tr("presence"),
            Permission::TransformOutgoing => tr("edit outgoing text"),
            Permission::SendMessages => tr("send messages"),
            Permission::Reactions => tr("reactions"),
            Permission::Clipboard => tr("clipboard"),
            Permission::Composer => tr("message box"),
            Permission::Storage => tr("storage"),
            Permission::Network => tr("network"),
            Permission::Decorations => tr("message badges"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A small "Source" link button (https only; the app opens it in the
/// browser).
fn source_link<'a>(app: &'a App, url: &'a str) -> Option<El<'a>> {
    if url.is_empty() {
        return None;
    }
    let p = app.theme.palette;
    Some(
        button(
            text(tr("Source"))
                .size(app.theme.metrics.font_s)
                .color(p.link),
        )
        .padding(Padding::from([6, 8]))
        .on_press(pm(PluginMsg::OpenLink(url.to_owned())))
        .style(theme::link_button(p))
        .into(),
    )
}

fn store_card<'a>(app: &'a App, e: &'a catalog::Entry) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let installed = app
        .plugins
        .scan
        .as_ref()
        .and_then(|s| s.get(&e.id))
        .map(|f| &f.manifest);
    let busy = app.plugins.page.busy.is_some();
    let installing = app.plugins.page.busy.as_deref() == Some(e.id.as_str());
    let mut by = format!("v{}", e.version);
    if !e.author.is_empty() {
        by.push_str(" · ");
        by.push_str(&e.author);
    }
    let mut head = row![
        text(e.name.as_str())
            .size(t.metrics.font_m)
            .font(INTER_SEMIBOLD)
            .color(p.header_text),
        text(by).size(t.metrics.font_s).color(p.text_muted),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let update = installed.is_some_and(|m| e.newer_than(m));
    if let Some(m) = installed {
        let label = if update {
            trf(
                tr("Update available (v{version} installed)"),
                &[("version", &m.version)],
            )
        } else {
            trf(tr("Installed · v{version}"), &[("version", &m.version)])
        };
        head = head.push(
            container(text(label).size(t.metrics.font_xs))
                .padding(Padding::from([1, 6]))
                .style(theme::plugin_badge(p, update)),
        );
    }
    let mut col = column![head].spacing(6);
    if !e.description.is_empty() {
        col = col.push(
            text(e.description.as_str())
                .size(t.metrics.font_s)
                .color(p.text_secondary),
        );
    }
    col = col.push(
        text(if e.permissions.is_empty() {
            tr("Permissions: none").to_owned()
        } else {
            trf(
                tr("Permissions: {list}"),
                &[("list", &permission_names(&e.permissions))],
            )
        })
        .size(t.metrics.font_xs)
        .color(p.text_muted),
    );
    if !e.network_hosts.is_empty() {
        col = col.push(
            text(trf(
                tr("Connects to: {hosts}"),
                &[("hosts", &e.network_hosts.join(", "))],
            ))
            .size(t.metrics.font_xs)
            .color(p.text_muted),
        );
    }
    let mut actions = row![Space::new().width(Length::Fill)]
        .spacing(8)
        .align_y(Alignment::Center);
    if let Some(why) = &e.blocked {
        actions = actions.push(
            text(match why {
                Blocked::App(v) => trf(tr("Needs Ferrocord {version} or newer"), &[("version", v)]),
                Blocked::Api(_) | Blocked::UnknownPermission => {
                    tr("Needs a newer Ferrocord").to_owned()
                }
            })
            .size(t.metrics.font_s)
            .color(p.text_muted),
        );
    }
    if let Some(link) = source_link(app, &e.homepage) {
        actions = actions.push(link);
    }
    let quiet = installed.is_some() && !update;
    let label = if installing {
        tr("Installing…")
    } else if update {
        tr("Update")
    } else if installed.is_some() {
        tr("Reinstall")
    } else {
        tr("Install")
    };
    actions = actions.push(
        button(text(label).size(t.metrics.font_s))
            .padding(Padding::from([6, 14]))
            .on_press_maybe(
                (e.installable() && !busy && app.plugins.dir.is_some())
                    .then(|| pm(PluginMsg::Get(e.id.clone()))),
            )
            .style(move |th, st| {
                if quiet {
                    theme::secondary_button(p)(th, st)
                } else {
                    theme::primary_button(p)(th, st)
                }
            }),
    );
    col = col.push(actions);
    container(col)
        .padding(12)
        .width(Length::Fill)
        .style(theme::plugin_card(p))
        .into()
}

/// The permissions list of a prompt (sensitive ones brighter), with hosts.
fn permission_list<'a>(app: &'a App, perms: &'a [Permission], hosts: &'a [String]) -> El<'a> {
    permission_list_with(app, perms, hosts, None)
}

/// [`permission_list`], plus the hosts the user added (`Some` for a plugin
/// with `user_network_hosts`).
fn permission_list_with<'a>(
    app: &'a App,
    perms: &'a [Permission],
    hosts: &'a [String],
    user_hosts: Option<Vec<String>>,
) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let mut col = column![].spacing(6);
    if perms.is_empty() {
        col = col.push(
            text(tr("It asks for no permissions."))
                .size(t.metrics.font_s)
                .color(p.text_secondary),
        );
    }
    for x in perms {
        col = col.push(
            text(format!("•  {}", x.describe()))
                .size(t.metrics.font_s)
                .color(if x.sensitive() {
                    p.header_text
                } else {
                    p.text_secondary
                }),
        );
    }
    for h in hosts {
        col = col.push(
            text(format!("      {h}"))
                .size(t.metrics.font_s)
                .font(theme::MONO)
                .color(p.header_text),
        );
    }
    if let Some(user) = user_hosts {
        col = col.push(
            text(format!(
                "      {}",
                tr("and the hosts you add on its card, now:")
            ))
            .size(t.metrics.font_s)
            .color(p.text_secondary),
        );
        if user.is_empty() {
            col = col.push(
                text(format!("      {}", tr("none yet")))
                    .size(t.metrics.font_s)
                    .color(p.text_muted),
            );
        }
        for h in user {
            col = col.push(
                text(format!("      {h}"))
                    .size(t.metrics.font_s)
                    .font(theme::MONO)
                    .color(p.header_text),
            );
        }
    }
    col.into()
}

/// "Install <plugin>?" with everything it will ask for when enabled.
fn install_prompt<'a>(app: &'a App, pending: &'a PendingInstall) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let (name, version, author, description, perms, hosts, homepage, origin) = match pending {
        PendingInstall::File { path, manifest: m } => (
            m.name.as_str(),
            m.version.as_str(),
            m.author.as_str(),
            m.description.as_str(),
            m.permissions.as_slice(),
            m.network_hosts.as_slice(),
            "",
            trf(tr("From the file {file}"), &[("file", &path.display())]),
        ),
        PendingInstall::Catalog(e) => (
            e.name.as_str(),
            e.version.as_str(),
            e.author.as_str(),
            e.description.as_str(),
            e.permissions.as_slice(),
            e.network_hosts.as_slice(),
            e.homepage.as_str(),
            trf(
                tr("Downloaded from {host} and checked against the catalog's SHA-256"),
                &[(
                    "host",
                    &url::Url::parse(&e.download_url)
                        .ok()
                        .and_then(|u| u.host_str().map(str::to_owned))
                        .unwrap_or_default(),
                )],
            ),
        ),
    };
    let mut by = format!("v{version}");
    if !author.is_empty() {
        by.push_str(" · ");
        by.push_str(author);
    }
    let upgrade = app
        .plugins
        .scan
        .as_ref()
        .and_then(|s| s.get(pending.id()))
        .is_some();
    let mut links = row![
        text(origin)
            .size(t.metrics.font_xs)
            .color(p.text_muted)
            .width(Length::Fill)
    ]
    .align_y(Alignment::Center);
    if let Some(link) = source_link(app, homepage) {
        links = links.push(link);
    }
    column![
        column![
            row![
                text(name)
                    .size(t.metrics.font_m)
                    .font(INTER_SEMIBOLD)
                    .color(p.header_text),
                text(by).size(t.metrics.font_s).color(p.text_muted),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text(description)
                .size(t.metrics.font_s)
                .color(p.text_secondary),
        ]
        .spacing(2),
        links,
        text(trf(
            tr("Install \u{201c}{name}\u{201d}? Once you turn it on, it will be able to:"),
            &[("name", &name)]
        ))
        .size(t.metrics.font_m)
        .font(INTER_MEDIUM)
        .color(p.text_normal),
        permission_list(app, perms, hosts),
        text(if upgrade {
            tr("This replaces the installed version and keeps its settings. If the new version asks for more permissions, it is turned off until you review them.")
        } else {
            tr("It is installed turned off. Nothing runs until you turn it on and accept these permissions.")
        })
        .size(t.metrics.font_xs)
        .color(p.text_muted),
        row![
            Space::new().width(Length::Fill),
            button(text(tr("Cancel")).size(t.metrics.font_m))
                .padding(Padding::from([8, 16]))
                .on_press(pm(PluginMsg::CancelInstall))
                .style(theme::secondary_button(p)),
            button(text(tr("Install")).size(t.metrics.font_m).color(p.accent_text))
                .padding(Padding::from([8, 16]))
                .on_press(pm(PluginMsg::ConfirmInstall))
                .style(theme::primary_button(p)),
        ]
        .spacing(8),
    ]
    .spacing(12)
    .into()
}

/// "Remove <plugin>?".
fn uninstall_prompt<'a>(app: &'a App, f: &'a Found) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    column![
        header(app, &f.manifest),
        text(trf(
            tr("Remove \u{201c}{name}\u{201d}? Its files, settings and stored data are deleted."),
            &[("name", &f.manifest.name)]
        ))
        .size(t.metrics.font_m)
        .font(INTER_MEDIUM)
        .color(p.text_normal),
        row![
            Space::new().width(Length::Fill),
            button(text(tr("Cancel")).size(t.metrics.font_m))
                .padding(Padding::from([8, 16]))
                .on_press(pm(PluginMsg::CancelUninstall))
                .style(theme::secondary_button(p)),
            button(text(tr("Remove")).size(t.metrics.font_m))
                .padding(Padding::from([8, 16]))
                .on_press(pm(PluginMsg::ConfirmUninstall))
                .style(theme::danger_button(p)),
        ]
        .spacing(8),
    ]
    .spacing(12)
    .into()
}

fn header<'a>(app: &'a App, m: &'a Manifest) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let mut by = format!("v{}", m.version);
    if !m.author.is_empty() {
        by.push_str(" · ");
        by.push_str(&m.author);
    }
    column![
        row![
            text(m.name.as_str())
                .size(t.metrics.font_m)
                .font(INTER_SEMIBOLD)
                .color(p.header_text),
            text(by).size(t.metrics.font_s).color(p.text_muted),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        text(m.description.as_str())
            .size(t.metrics.font_s)
            .color(p.text_secondary),
    ]
    .spacing(2)
    .width(Length::Fill)
    .into()
}

fn card<'a>(app: &'a App, f: &'a Found) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let m = &f.manifest;
    let enabled = app.plugins.state.is_enabled(&m.id);
    let record = app.plugins.state.plugins.get(&m.id);
    let mut col = column![
        row![
            header(app, m),
            toggler(enabled)
                .on_toggle(|_| pm(PluginMsg::Toggle(m.id.clone())))
                .size(22.0)
                .style(theme::switch(p)),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    ]
    .spacing(8);
    if let Some(reason) = record.and_then(|r| r.disabled_reason.as_deref()) {
        col = col.push(text(reason).size(t.metrics.font_s).color(p.danger));
    }
    if !m.permissions.is_empty() {
        col = col.push(
            text(trf(
                tr("Permissions: {list}"),
                &[("list", &permission_names(&m.permissions))],
            ))
            .size(t.metrics.font_xs)
            .color(p.text_muted),
        );
    }
    if !m.network_hosts.is_empty() {
        col = col.push(
            text(trf(
                tr("Connects to: {hosts}"),
                &[("hosts", &m.network_hosts.join(", "))],
            ))
            .size(t.metrics.font_xs)
            .color(p.text_muted),
        );
    }
    if m.user_network_hosts {
        col = col.push(user_hosts(app, m));
    }
    if !m.ignored_keys.is_empty() {
        col = col.push(
            text(trf(
                tr("Ignored manifest keys (made for a newer Ferrocord?): {keys}"),
                &[("keys", &m.ignored_keys.join(", "))],
            ))
            .size(t.metrics.font_xs)
            .color(p.text_muted),
        );
    }
    if !m.commands.is_empty() {
        let cmds: Vec<String> = m.commands.iter().map(|c| format!("/{}", c.name)).collect();
        col = col.push(
            text(trf(tr("Commands: {list}"), &[("list", &cmds.join(" "))]))
                .size(t.metrics.font_xs)
                .color(p.text_muted),
        );
    }
    if !m.settings.is_empty() {
        let values = m.effective_settings(&record.map(|r| r.settings.clone()).unwrap_or_default());
        for s in &m.settings {
            let v = values.get(&s.key).cloned().unwrap_or(s.default.clone());
            col = col.push(setting_row(app, m, s, v));
        }
    }
    let mut actions = row![Space::new().width(Length::Fill)]
        .spacing(8)
        .align_y(Alignment::Center);
    actions = actions.push(
        button(text(tr("Uninstall")).size(t.metrics.font_s))
            .padding(Padding::from([4, 10]))
            .on_press_maybe(
                (app.plugins.page.busy.is_none() && !app.cfg.mock)
                    .then(|| pm(PluginMsg::Uninstall(m.id.clone()))),
            )
            .style(theme::secondary_button(p)),
    );
    col = col.push(actions);
    container(col)
        .padding(12)
        .width(Length::Fill)
        .style(theme::plugin_card(p))
        .into()
}

/// The hosts the user added to a plugin with `user_network_hosts`, and a
/// box to add one.
fn user_hosts<'a>(app: &'a App, m: &'a Manifest) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let added = app
        .plugins
        .state
        .plugins
        .get(&m.id)
        .map(|r| r.extra_hosts(m))
        .unwrap_or_default();
    let mut col = column![
        text(tr("Extra hosts"))
            .size(t.metrics.font_s)
            .color(p.text_normal),
        text(tr(
            "Hosts you add here can be reached by this plugin too (HTTPS only, public domain names)."
        ))
        .size(t.metrics.font_xs)
        .color(p.text_muted),
    ]
    .spacing(4);
    for h in added {
        col = col.push(
            row![
                text(h.clone())
                    .size(t.metrics.font_s)
                    .font(theme::MONO)
                    .color(p.header_text)
                    .width(Length::Fill),
                button(text(tr("Remove")).size(t.metrics.font_xs))
                    .padding(Padding::from([3, 8]))
                    .on_press(pm(PluginMsg::RemoveHost(m.id.clone(), h)))
                    .style(theme::secondary_button(p)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    let draft = app
        .plugins
        .page
        .host_drafts
        .get(&m.id)
        .map_or("", String::as_str);
    let id = m.id.clone();
    let full = app
        .plugins
        .state
        .plugins
        .get(&m.id)
        .is_some_and(|r| r.user_hosts.len() >= manifest::MAX_USER_HOSTS);
    let can_add = !draft.trim().is_empty() && !full;
    col = col.push(
        row![
            text_input("api.example.com", draft)
                .on_input(move |s| pm(PluginMsg::EditHost(id.clone(), s)))
                .on_submit_maybe(can_add.then(|| pm(PluginMsg::AddHost(m.id.clone()))))
                .size(t.metrics.font_s)
                .padding(6)
                .width(Length::Fill)
                .style(theme::input(p, p.bg_app)),
            button(text(tr("Add host")).size(t.metrics.font_xs))
                .padding(Padding::from([5, 10]))
                .on_press_maybe(can_add.then(|| pm(PluginMsg::AddHost(m.id.clone()))))
                .style(theme::secondary_button(p)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    );
    col.into()
}

/// A `secret` setting: a masked box (empty: never filled from the
/// keyring), Save and Clear, and whether a value is stored.
fn secret_control<'a>(app: &'a App, m: &'a Manifest, key: &'a str) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let id = m.id.clone();
    let k = key.to_owned();
    let draft = app
        .plugins
        .page
        .drafts
        .get(&(m.id.clone(), key.to_owned()))
        .map_or("", String::as_str);
    let set = app
        .plugins
        .state
        .plugins
        .get(&m.id)
        .is_some_and(|r| r.secrets_set.iter().any(|s| s == key));
    let save = (!draft.is_empty()).then(|| pm(PluginMsg::SaveSecret(m.id.clone(), key.to_owned())));
    let mut r = row![
        text_input(
            if set {
                tr("Saved: type to replace")
            } else {
                tr("Not set")
            },
            draft
        )
        .secure(true)
        .on_input(move |s| pm(PluginMsg::EditSecret(id.clone(), k.clone(), s)))
        .on_submit_maybe(save.clone())
        .size(t.metrics.font_s)
        .padding(6)
        .width(160)
        .style(theme::input(p, p.bg_app)),
        button(text(tr("Save")).size(t.metrics.font_xs))
            .padding(Padding::from([5, 10]))
            .on_press_maybe(save)
            .style(theme::secondary_button(p)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if set {
        r = r.push(
            button(text(tr("Clear")).size(t.metrics.font_xs))
                .padding(Padding::from([5, 10]))
                .on_press(pm(PluginMsg::ClearSecret(m.id.clone(), key.to_owned())))
                .style(theme::secondary_button(p)),
        );
    }
    r.into()
}

fn setting_row<'a>(
    app: &'a App,
    m: &'a Manifest,
    s: &'a crate::plugins::manifest::SettingSpec,
    v: SettingValue,
) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let label = column![
        text(s.label.as_str())
            .size(t.metrics.font_s)
            .color(p.text_normal),
        text(s.description.as_str())
            .size(t.metrics.font_xs)
            .color(p.text_muted),
    ]
    .spacing(1)
    .width(Length::Fill);
    let (id, key) = (m.id.clone(), s.key.clone());
    let control: El<'a> = match (&s.kind, v) {
        (SettingKind::Secret { .. }, _) => secret_control(app, m, &s.key),
        (SettingKind::Bool, v) => toggler(v.as_bool().unwrap_or(false))
            .on_toggle(move |b| pm(PluginMsg::SetBool(id.clone(), key.clone(), b)))
            .size(18.0)
            .style(theme::switch(p))
            .into(),
        (SettingKind::Choice { choices }, v) => {
            let cur = v.as_str().unwrap_or_default().to_owned();
            let mut r = row![].spacing(4);
            for c in choices {
                let selected = *c == cur;
                r = r.push(
                    button(text(c.as_str()).size(t.metrics.font_xs))
                        .padding(Padding::from([3, 8]))
                        .on_press(pm(PluginMsg::SetChoice(id.clone(), key.clone(), c.clone())))
                        .style(move |th, st| {
                            if selected {
                                theme::primary_button(p)(th, st)
                            } else {
                                theme::secondary_button(p)(th, st)
                            }
                        }),
                );
            }
            r.into()
        }
        (SettingKind::Int { .. } | SettingKind::Str { .. }, v) => {
            let shown = app
                .plugins
                .page
                .drafts
                .get(&(id.clone(), key.clone()))
                .cloned()
                .unwrap_or_else(|| match v {
                    SettingValue::Int(i) => i.to_string(),
                    SettingValue::Str(s) => s,
                    SettingValue::Bool(b) => b.to_string(),
                });
            text_input("", &shown)
                .on_input(move |s| pm(PluginMsg::EditText(id.clone(), key.clone(), s)))
                .size(t.metrics.font_s)
                .padding(6)
                .width(200)
                .style(theme::input(p, p.bg_app))
                .into()
        }
    };
    row![label, control]
        .spacing(12)
        .align_y(Alignment::Center)
        .into()
}

/// "Enable <plugin>?" with everything it may do.
fn prompt<'a>(app: &'a App, f: &'a Found) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let m = &f.manifest;
    let user_hosts = m.user_network_hosts.then(|| {
        app.plugins
            .state
            .plugins
            .get(&m.id)
            .map(|r| r.extra_hosts(m))
            .unwrap_or_default()
    });
    let perms = permission_list_with(app, &m.permissions, &m.network_hosts, user_hosts);
    column![
        header(app, m),
        text(trf(tr("Enable \u{201c}{name}\u{201d}? It will be able to:"), &[("name", &m.name)]))
            .size(t.metrics.font_m)
            .font(INTER_MEDIUM)
            .color(p.text_normal),
        perms,
        text(tr("Plugins are third-party code. Ferrocord limits them to these permissions, but only enable plugins you trust."))
            .size(t.metrics.font_xs)
            .color(p.text_muted),
        row![
            Space::new().width(Length::Fill),
            button(text(tr("Cancel")).size(14))
                .padding(Padding::from([8, 16]))
                .on_press(pm(PluginMsg::CancelPrompt))
                .style(theme::secondary_button(p)),
            button(text(tr("Enable")).size(14).color(p.accent_text))
                .padding(Padding::from([8, 16]))
                .on_press(pm(PluginMsg::ConfirmEnable))
                .style(theme::primary_button(p)),
        ]
        .spacing(8),
    ]
    .spacing(12)
    .into()
}

/// Plugin decorations under a message (`None`: there are none).
pub fn decorations<'a>(app: &'a App, m: MessageId) -> Option<El<'a>> {
    let items = app.plugins.decorations.get(m.0);
    if items.is_empty() {
        return None;
    }
    let t = &app.theme;
    let p = t.palette;
    let mut badges = row![].spacing(4);
    let mut lines = column![].spacing(2);
    let (mut any_badge, mut any_line) = (false, false);
    for (_, d) in items {
        match d.kind {
            DecorationKind::Line if !d.text.is_empty() => {
                any_line = true;
                let line = text(d.text.as_str())
                    .size(t.metrics.font_s)
                    .color(p.text_muted);
                lines = lines.push(with_tooltip(app, line, d.tooltip.as_deref()));
            }
            DecorationKind::Badge | DecorationKind::Highlight if !d.text.is_empty() => {
                any_badge = true;
                badges = badges.push(badge(app, d));
            }
            _ => {}
        }
    }
    if !any_badge && !any_line {
        return None;
    }
    let mut col = column![].spacing(4);
    if any_line {
        col = col.push(lines);
    }
    if any_badge {
        col = col.push(badges);
    }
    Some(col.into())
}

fn badge<'a>(app: &'a App, d: &'a Decoration) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let pill = container(text(d.text.as_str()).size(t.metrics.font_xs))
        .padding(Padding::from([1, 6]))
        .style(theme::plugin_badge(p, d.kind == DecorationKind::Highlight));
    with_tooltip(app, pill, d.tooltip.as_deref())
}

/// `content` with a host-rendered tooltip (any decoration kind).
fn with_tooltip<'a>(app: &'a App, content: impl Into<El<'a>>, tip: Option<&'a str>) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    match tip {
        Some(tip) => tooltip(
            content,
            container(text(tip).size(t.metrics.font_s).color(p.text_normal))
                .padding(6)
                .style(theme::popup(p)),
            tooltip::Position::Top,
        )
        .into(),
        None => content.into(),
    }
}

/// Context-menu entries the running plugins add to a message (actions
/// whose `when` conditions hold for it).
pub fn menu_entries(app: &App, m: MessageId) -> Vec<(String, Message)> {
    if !app.plugins.is_running() {
        return Vec::new();
    }
    let facts = app
        .open_channel()
        .and_then(|c| app.chat.message(c, m))
        .map(|msg| manifest::MessageFacts {
            mine: Some(msg.author.id) == app.chat.me_id(),
            has_links: manifest::has_link(&msg.content),
            has_attachments: !msg.attachments.is_empty(),
            has_embeds: !msg.embeds.is_empty(),
            has_content: !msg.content.trim().is_empty(),
            in_guild: msg.guild_id.is_some(),
        });
    let Some(facts) = facts else {
        return Vec::new();
    };
    app.plugins
        .actions()
        .filter(|(_, a)| a.applies(&facts))
        .map(|(plugin, a)| {
            (
                a.label.clone(),
                pm(PluginMsg::Action {
                    plugin: plugin.to_owned(),
                    action: a.id.clone(),
                    message: m,
                }),
            )
        })
        .collect()
}
