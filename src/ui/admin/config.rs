// SPDX-License-Identifier: GPL-3.0-only
//! Server settings (AdminConfigScreen): System/Configuration ("" = General) or a named section
//! (encoding, network, metadata, livetv, branding), edited field by field and saved whole, so
//! nothing this app doesn't show is lost.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use serde_json::Value;
#[cfg(feature = "testhooks")]
use serde_json::json;

use super::{client, json_fields_editor, loader, page, run};
use crate::i18n::t;
use crate::ui::widgets;
use crate::ui::window::Window;

pub fn open(win: &Window, section: &'static str, title: &str) {
    let save = gtk::Button::builder().icon_name("document-save-symbolic").tooltip_text(t("Save")).css_classes(["flat"]).sensitive(false).build();
    let edited: Rc<RefCell<Option<Rc<RefCell<Value>>>>> = Rc::new(RefCell::new(None));
    let (s2, e2) = (save.clone(), edited.clone());
    let (stack, reload) = loader(
        move || async move {
            let c = client()?;
            if section.is_empty() { c.server_config().await } else { c.named_config(section).await }
        },
        move |cfg, _| {
            let obj = Rc::new(RefCell::new(cfg));
            e2.replace(Some(obj.clone()));
            s2.set_sensitive(false);
            editor(obj, &s2)
        },
    );
    let (pg, header) = page(title, &stack, false);
    header.pack_end(&save);
    let w = win.clone();
    save.connect_clicked(move |b| {
        let Some(obj) = edited.borrow().clone() else { return };
        let Ok(c) = client() else { return };
        let cfg = obj.borrow().clone();
        let (r, b) = (reload.clone(), b.clone());
        run(&w, async move { if section.is_empty() { c.save_server_config(&cfg).await } else { c.save_named_config(section, &cfg).await } }, Some(t("Saved")), move || {
            b.set_sensitive(false);
            r();
        });
    });
    win.push(&pg);
}

fn editor(obj: Rc<RefCell<Value>>, save: &gtk::Button) -> gtk::Widget {
    let body = widgets::column();
    let banner = widgets::text(t("Unsaved changes - tap save at the top. Some settings need a server restart."), &["accent-text", "caption"]);
    banner.set_margin_start(18);
    banner.set_margin_end(18);
    banner.set_margin_top(12);
    banner.set_visible(false);
    body.append(&banner);
    let (b, s) = (banner.clone(), save.clone());
    body.append(&json_fields_editor(obj, &[], Rc::new(move || {
        b.set_visible(true);
        s.set_sensitive(true);
    })));
    body.upcast()
}

/// Test target: the settings editor with fixed sample data (no network), to check the layout.
#[cfg(feature = "testhooks")]
pub fn open_sample(win: &Window) {
    let sample = json!({
        "EnableHardwareEncoding": true,
        "EnableTonemapping": false,
        "EncodingThreadCount": -1,
        "DownMixAudioBoost": 2.0,
        "HardwareAccelerationType": "none",
        "TranscodingTempPath": null,
        "CertificatePassword": "",
        "HardwareDecodingCodecs": ["h264", "vc1"],
        "LocalNetworkSubnets": [],
        "PathSubstitutions": [{"From": "/a", "To": "/b"}],
        "MetadataOptions": {"ItemType": "Movie"}
    });
    let save = gtk::Button::builder().icon_name("document-save-symbolic").tooltip_text(t("Save")).css_classes(["flat"]).sensitive(false).build();
    let body = editor(Rc::new(RefCell::new(sample)), &save);
    let (pg, header) = page(t("Playback and transcoding"), &body, false);
    header.pack_end(&save);
    win.push(&pg);
}
