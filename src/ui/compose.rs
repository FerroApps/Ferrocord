//! Views around the message box: the autocomplete list.

use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Length, Padding};

use super::emoji_font::emoji_text;
use super::theme::{self, INTER};
use super::{El, ui};
use crate::app::App;
use crate::app::compose::ComposeUi;

/// The autocomplete list shown on top of the message box.
pub fn suggestions<'a>(app: &'a App) -> Option<El<'a>> {
    let p = app.theme.palette;
    let state = &app.compose;
    if state.suggestions.is_empty() {
        return None;
    }
    let mut col = column![].spacing(2);
    for (i, s) in state.suggestions.iter().enumerate() {
        let active = i == state.selected;
        col = col.push(
            button(
                row![
                    container(emoji_text(
                        s.label.clone(),
                        14.0,
                        p.text_normal,
                        INTER,
                        false
                    ))
                    .width(Length::Fill),
                    text(s.detail.clone()).size(12).color(p.text_muted),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([4, 8]))
            .on_press(ui(ComposeUi::Pick(i).into()))
            .style(move |t, status| {
                let mut st = theme::icon_button(p)(t, status);
                if active {
                    st.background = Some(iced::Background::Color(p.bg_selected));
                }
                st
            }),
        );
    }
    Some(
        container(col)
            .width(Length::Fill)
            .padding(8)
            .style(theme::popup(p))
            .into(),
    )
}
