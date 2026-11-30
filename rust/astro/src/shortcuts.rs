//! Atajos de teclado del navegador, los mismos que la versión C# (`OnPreviewKeyDown`). Llegan por dos caminos con el
//! mismo mapa de teclas virtuales: con el foco dentro de la página los avisa WebView2 (`AcceleratorKeyPressed`; los
//! modificadores se leen con `GetKeyState`, que WebView2 sincroniza antes de avisar) y con el foco en la barra, winit.

use slint::winit_030::winit::keyboard::KeyCode;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    NewTab,
    ReopenClosed,
    PrivateWindow,
    CloseTab,
    FocusAddress,
    ToggleBookmark,
    History,
    Downloads,
    Find,
    Print,
    ClearData,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    NextTab,
    PreviousTab,
    /// Ctrl+1..8: la pestaña n (desde 0).
    Tab(u8),
    /// Ctrl+9: la última.
    LastTab,
    Reload,
    Back,
    Forward,
    Fullscreen,
    ExitFullscreen,
}

const VK_TAB: u32 = 0x09;
const VK_ESCAPE: u32 = 0x1B;
const VK_LEFT: u32 = 0x25;
const VK_RIGHT: u32 = 0x27;
const VK_DELETE: u32 = 0x2E;
const VK_NUMPAD0: u32 = 0x60;
const VK_ADD: u32 = 0x6B;
const VK_SUBTRACT: u32 = 0x6D;
const VK_F5: u32 = 0x74;
const VK_F6: u32 = 0x75;
const VK_F11: u32 = 0x7A;
const VK_OEM_PLUS: u32 = 0xBB;
const VK_OEM_MINUS: u32 = 0xBD;

fn down(vk: u16) -> bool {
    unsafe { GetKeyState(vk as i32) < 0 }
}

/// Modificadores apretados ahora: (ctrl, alt, shift).
pub fn modifiers() -> (bool, bool, bool) {
    (down(VK_CONTROL.0), down(VK_MENU.0), down(VK_SHIFT.0))
}

/// El comando de la tecla virtual `vk` con esos modificadores. `fullscreen`: Escape sólo sale de pantalla completa.
pub fn map(vk: u32, ctrl: bool, alt: bool, shift: bool, fullscreen: bool) -> Option<Command> {
    use Command::*;
    let key = |c: char| vk == c as u32;
    let cmd = match () {
        _ if ctrl && !shift && key('T') => NewTab,
        _ if ctrl && shift && key('T') => ReopenClosed,
        _ if ctrl && shift && key('N') => PrivateWindow,
        _ if ctrl && key('W') => CloseTab,
        _ if (ctrl && key('L')) || (alt && key('D')) || vk == VK_F6 => FocusAddress,
        _ if ctrl && !shift && key('D') => ToggleBookmark,
        _ if ctrl && key('H') => History,
        _ if ctrl && key('J') => Downloads,
        _ if ctrl && key('F') => Find,
        _ if ctrl && key('P') => Print,
        _ if ctrl && shift && vk == VK_DELETE => ClearData,
        _ if ctrl && (vk == VK_OEM_PLUS || vk == VK_ADD) => ZoomIn,
        _ if ctrl && (vk == VK_OEM_MINUS || vk == VK_SUBTRACT) => ZoomOut,
        _ if ctrl && (key('0') || vk == VK_NUMPAD0) => ZoomReset,
        _ if ctrl && vk == VK_TAB => {
            if shift {
                PreviousTab
            } else {
                NextTab
            }
        }
        _ if ctrl && (u32::from(b'1')..=u32::from(b'8')).contains(&vk) => Tab((vk - u32::from(b'1')) as u8),
        _ if ctrl && key('9') => LastTab,
        _ if vk == VK_F5 || (ctrl && key('R')) => Reload,
        _ if alt && vk == VK_LEFT => Back,
        _ if alt && vk == VK_RIGHT => Forward,
        _ if vk == VK_F11 => Fullscreen,
        _ if vk == VK_ESCAPE && fullscreen => ExitFullscreen,
        _ => return None,
    };
    Some(cmd)
}

/// Tecla virtual de Windows de una tecla física de winit (sólo las que usan los atajos).
pub fn vk_of(code: KeyCode) -> Option<u32> {
    use KeyCode::*;
    let letter = |c: char| Some(c as u32);
    match code {
        KeyA => letter('A'),
        KeyD => letter('D'),
        KeyF => letter('F'),
        KeyH => letter('H'),
        KeyJ => letter('J'),
        KeyL => letter('L'),
        KeyN => letter('N'),
        KeyP => letter('P'),
        KeyR => letter('R'),
        KeyT => letter('T'),
        KeyW => letter('W'),
        Digit0 => letter('0'),
        Digit1 => letter('1'),
        Digit2 => letter('2'),
        Digit3 => letter('3'),
        Digit4 => letter('4'),
        Digit5 => letter('5'),
        Digit6 => letter('6'),
        Digit7 => letter('7'),
        Digit8 => letter('8'),
        Digit9 => letter('9'),
        Numpad0 => Some(VK_NUMPAD0),
        NumpadAdd => Some(VK_ADD),
        NumpadSubtract => Some(VK_SUBTRACT),
        Equal => Some(VK_OEM_PLUS),
        Minus => Some(VK_OEM_MINUS),
        Tab => Some(VK_TAB),
        Escape => Some(VK_ESCAPE),
        ArrowLeft => Some(VK_LEFT),
        ArrowRight => Some(VK_RIGHT),
        Delete => Some(VK_DELETE),
        F5 => Some(VK_F5),
        F6 => Some(VK_F6),
        F11 => Some(VK_F11),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(vk: u32, ctrl: bool, alt: bool, shift: bool) -> Option<Command> {
        map(vk, ctrl, alt, shift, false)
    }

    #[test]
    fn maps_like_csharp() {
        use Command::*;
        assert_eq!(m('T' as u32, true, false, false), Some(NewTab));
        assert_eq!(m('T' as u32, true, false, true), Some(ReopenClosed));
        assert_eq!(m('N' as u32, true, false, true), Some(PrivateWindow));
        assert_eq!(m('W' as u32, true, false, false), Some(CloseTab));
        assert_eq!(m('D' as u32, false, true, false), Some(FocusAddress));
        assert_eq!(m(VK_F6, false, false, false), Some(FocusAddress));
        assert_eq!(m('D' as u32, true, false, false), Some(ToggleBookmark));
        assert_eq!(m(VK_DELETE, true, false, true), Some(ClearData));
        assert_eq!(m(VK_OEM_PLUS, true, false, false), Some(ZoomIn));
        assert_eq!(m(VK_NUMPAD0, true, false, false), Some(ZoomReset));
        assert_eq!(m(VK_TAB, true, false, true), Some(PreviousTab));
        assert_eq!(m('1' as u32, true, false, false), Some(Tab(0)));
        assert_eq!(m('8' as u32, true, false, false), Some(Tab(7)));
        assert_eq!(m('9' as u32, true, false, false), Some(LastTab));
        assert_eq!(m('R' as u32, true, false, false), Some(Reload));
        assert_eq!(m(VK_LEFT, false, true, false), Some(Back));
        assert_eq!(m(VK_F11, false, false, false), Some(Fullscreen));
        assert_eq!(m(VK_ESCAPE, false, false, false), None);
        assert_eq!(map(VK_ESCAPE, false, false, false, true), Some(ExitFullscreen));
        assert_eq!(m('T' as u32, false, false, false), None);
    }

    #[test]
    fn winit_keys_reach_the_same_map() {
        assert_eq!(vk_of(KeyCode::KeyT), Some('T' as u32));
        assert_eq!(vk_of(KeyCode::Equal), Some(VK_OEM_PLUS));
        assert_eq!(vk_of(KeyCode::KeyZ), None);
    }
}
