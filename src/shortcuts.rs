use crate::look::MAC;

macro_rules! primary {
    ($keys:literal) => {
        if crate::look::MAC {
            concat!("cmd-", $keys)
        } else {
            concat!("ctrl-", $keys)
        }
    };
}

pub(crate) use primary;

const fn written(on_linux: &'static str, on_mac: &'static str) -> &'static str {
    if MAC { on_mac } else { on_linux }
}

pub const OPEN_GPX: &str = written("Ctrl+O", "⌘O");
pub const TAB_CAMPSITES: &str = written("Ctrl+1", "⌘1");
pub const TAB_ROADBOOK: &str = written("Ctrl+2", "⌘2");
pub const SWITCH_TABS: &str = written("Ctrl+1 / Ctrl+2", "⌘1 / ⌘2");
pub const PRINT_ROADBOOK: &str = written("Ctrl+P", "⌘P");
pub const FIND: &str = written("Ctrl+F", "⌘F");
pub const PREVIOUS_NEXT: &str = written("Alt+↑ / Alt+↓", "⌥↑ / ⌥↓");
pub const REFRESH: &str = written("Ctrl+R", "⌘R");
pub const EXPORT: &str = written("Ctrl+E", "⌘E");
pub const COPY_LIST: &str = written("Ctrl+Shift+C", "⇧⌘C");
pub const COPY_PHONE: &str = written("Ctrl+C", "⌘C");
pub const FIT_MAP: &str = written("Ctrl+L", "⌘L");
pub const SETTINGS: &str = written("Ctrl+,", "⌘,");
pub const TEXT_SIZE: &str = written("Ctrl+Plus, Ctrl+Minus, Ctrl+0", "⌘+, ⌘−, ⌘0");
pub const SHORTCUTS: &str = written("F1", "⌘/ or F1");
pub const QUIT: &str = written("Ctrl+Q", "⌘Q");

pub const ALL: [(&str, &str); 15] = [
    (OPEN_GPX, "Open GPX file"),
    (SWITCH_TABS, "Switch Campsites / Roadbook tab"),
    (PRINT_ROADBOOK, "Print roadbook"),
    (FIND, "Filter campsites"),
    (PREVIOUS_NEXT, "Previous / next campsite"),
    (COPY_PHONE, "Copy selected phone number"),
    (COPY_LIST, "Copy campsite list"),
    (EXPORT, "Export campsites"),
    (REFRESH, "Refresh Overpass query"),
    (FIT_MAP, "Fit map to GPX track"),
    ("Esc", "Close search or dialog"),
    (SETTINGS, "Settings"),
    (TEXT_SIZE, "Text size"),
    (SHORTCUTS, "These shortcuts"),
    (QUIT, "Quit"),
];
