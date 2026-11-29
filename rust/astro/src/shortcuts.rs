//! Atajos de teclado del navegador, los mismos que la versión C#. Con el foco dentro de la página los avisa WebView2
//! (`AcceleratorKeyPressed`); los modificadores se leen con `GetKeyState`, que WebView2 sincroniza antes de avisar.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_F5, VK_LEFT, VK_MENU, VK_RIGHT, VK_SHIFT, VK_TAB,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    NewTab,
    CloseTab,
    FocusAddress,
    Reload,
    Back,
    Forward,
    NextTab,
}

fn down(vk: u16) -> bool {
    unsafe { GetKeyState(vk as i32) < 0 }
}

/// El comando de la tecla `vk` con los modificadores que estén apretados ahora.
pub fn command(vk: u32) -> Option<Command> {
    let ctrl = down(VK_CONTROL.0);
    let alt = down(VK_MENU.0);
    let shift = down(VK_SHIFT.0);
    map(vk, ctrl, alt, shift)
}

fn map(vk: u32, ctrl: bool, alt: bool, shift: bool) -> Option<Command> {
    use Command::*;
    let key = |c: char| vk == c as u32;
    match () {
        _ if ctrl && !alt && !shift && key('T') => Some(NewTab),
        _ if ctrl && !alt && !shift && key('W') => Some(CloseTab),
        _ if ctrl && !alt && !shift && key('L') => Some(FocusAddress),
        _ if alt && !ctrl && vk == u32::from(VK_LEFT.0) => Some(Back),
        _ if alt && !ctrl && vk == u32::from(VK_RIGHT.0) => Some(Forward),
        _ if ctrl && !alt && vk == u32::from(VK_TAB.0) && !shift => Some(NextTab),
        _ if !ctrl && !alt && vk == u32::from(VK_F5.0) => Some(Reload),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_like_csharp() {
        assert_eq!(map('T' as u32, true, false, false), Some(Command::NewTab));
        assert_eq!(map('W' as u32, true, false, false), Some(Command::CloseTab));
        assert_eq!(map('L' as u32, true, false, false), Some(Command::FocusAddress));
        assert_eq!(map(u32::from(VK_LEFT.0), false, true, false), Some(Command::Back));
        assert_eq!(map(u32::from(VK_F5.0), false, false, false), Some(Command::Reload));
        assert_eq!(map('T' as u32, false, false, false), None);
        assert_eq!(map('T' as u32, true, false, true), None);
    }
}
