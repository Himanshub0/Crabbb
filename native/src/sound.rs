#![allow(dead_code)]

#[link(name = "kernel32")]
extern "system" {
    fn Beep(dwFreq: u32, dwDuration: u32) -> i32;
}

pub fn play_keydown_cue(enabled: bool) {
    if !enabled {
        return;
    }
    std::thread::spawn(|| unsafe {
        let _ = Beep(880, 28);
    });
}

pub fn play_keyup_cue(enabled: bool) {
    if !enabled {
        return;
    }
    std::thread::spawn(|| unsafe {
        let _ = Beep(660, 24);
    });
}
