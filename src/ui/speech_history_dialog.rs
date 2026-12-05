//! Ctrl+H: the last things sent to speech, most recent first.

use wxdragon::prelude::*;

/// Shows `history` (most recent first). Copy puts the selected entry on the clipboard.
pub fn show_speech_history(parent: &dyn WxWidget, history: &[String]) {
    let dialog = Dialog::builder(parent, "Speech history")
        .with_style(DialogStyle::DefaultDialogStyle | DialogStyle::ResizeBorder)
        .build();
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    let list = ListBox::builder(&dialog).build();
    list.set_min_size(Size::new(480, 300));
    // Each entry is one line in the list; Copy still copies the original text.
    let items: Vec<String> = history.iter().map(|text| text.replace(['\r', '\n'], " ")).collect();
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    list.set_items(&items);
    if !history.is_empty() {
        list.set_selection(0, true);
    }
    sizer.add(&list, 1, SizerFlag::Expand | SizerFlag::All, 6);

    let buttons = BoxSizer::builder(Orientation::Horizontal).build();
    let copy = Button::builder(&dialog).with_label("&Copy").build();
    // ID_CANCEL makes Escape close the dialog too.
    let close = Button::builder(&dialog).with_id(ID_CANCEL).with_label("Close").build();
    copy.enable(!history.is_empty());
    let history = history.to_vec();
    copy.on_click(move |_| {
        if let Some(text) = list.get_selection().and_then(|i| history.get(i as usize)) {
            Clipboard::get().set_text(text);
        }
        list.set_focus();
    });
    buttons.add(&copy, 0, SizerFlag::All, 6);
    buttons.add(&close, 0, SizerFlag::All, 6);
    sizer.add_sizer(&buttons, 0, SizerFlag::AlignRight, 0);
    dialog.set_sizer_and_fit(sizer, true);
    dialog.centre();
    if items.is_empty() {
        close.set_focus();
    } else {
        list.set_focus();
    }
    dialog.show_modal();
    dialog.destroy();
}
