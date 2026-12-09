//! Global hotkeys that work while a game has focus, through the Win32 `RegisterHotKey` API.
//!
//! `RegisterHotKey` has to be called on the thread that receives the messages, so one thread owns
//! every hotkey; the UI hands it a new set by posting it a message.

use std::sync::{Arc, Mutex};

use crate::keys::Hotkey;

/// What one registered hotkey does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Play(String),
    StopAll,
    Voice(crate::player::VoiceRequest),
}

type OnPress = Box<dyn Fn(&Action) + Send + Sync>;
type OnFailed = Box<dyn Fn(Vec<String>) + Send + Sync>;

pub struct Hotkeys {
    /// What each registered id does; read by the hotkey thread when a key is pressed.
    actions: Arc<Mutex<Vec<(i32, Action)>>>,
    imp: imp::Thread,
}

impl Hotkeys {
    /// `on_press` runs on the hotkey thread; `on_failed` gets the labels of combos another
    /// program already owns.
    pub fn start(
        on_press: impl Fn(&Action) + Send + Sync + 'static,
        on_failed: impl Fn(Vec<String>) + Send + Sync + 'static,
    ) -> Self {
        let actions: Arc<Mutex<Vec<(i32, Action)>>> = Arc::default();
        let lookup = actions.clone();
        let on_press: OnPress = Box::new(on_press);
        let pressed = move |id: i32| {
            let action = lookup.lock().ok().and_then(|a| a.iter().find(|(i, _)| *i == id).map(|(_, a)| a.clone()));
            if let Some(a) = action {
                on_press(&a);
            }
        };
        let on_failed: OnFailed = Box::new(on_failed);
        Self { actions, imp: imp::Thread::spawn(Box::new(pressed), on_failed) }
    }

    /// Replaces every registered hotkey.
    pub fn set(&self, keys: Vec<(Hotkey, Action)>) {
        let mut registrations = Vec::with_capacity(keys.len());
        let mut actions = Vec::with_capacity(keys.len());
        for (i, (hk, action)) in keys.into_iter().enumerate() {
            let id = i as i32 + 1;
            registrations.push((id, hk));
            actions.push((id, action));
        }
        if let Ok(mut a) = self.actions.lock() {
            *a = actions;
        }
        self.imp.register(registrations);
    }

    /// Releases every hotkey (while the "press a key" dialog is open).
    pub fn suspend(&self) {
        self.imp.register(Vec::new());
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        self.imp.stop();
    }
}

#[cfg(windows)]
mod imp {
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};

    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY, WM_QUIT,
    };

    use crate::keys::Hotkey;

    const WM_UPDATE: u32 = WM_APP + 1;

    pub struct Thread {
        tid: u32,
        pending: Arc<Mutex<Vec<(i32, Hotkey)>>>,
    }

    impl Thread {
        pub fn spawn(on_press: Box<dyn Fn(i32) + Send>, on_failed: super::OnFailed) -> Self {
            let pending: Arc<Mutex<Vec<(i32, Hotkey)>>> = Arc::default();
            let wanted = pending.clone();
            let (tx, rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("hotkeys".into())
                .spawn(move || {
                    // SAFETY: all Win32 calls below get valid pointers to the local `msg`; the
                    // ids registered are the ones unregistered, on this same thread.
                    unsafe {
                        let mut msg: MSG = std::mem::zeroed();
                        PeekMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE); // creates the queue
                        let _ = tx.send(GetCurrentThreadId());
                        let mut active: Vec<i32> = Vec::new();
                        while GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                            if msg.message == WM_HOTKEY {
                                on_press(msg.wParam as i32);
                            } else if msg.message == WM_UPDATE {
                                for id in active.drain(..) {
                                    UnregisterHotKey(std::ptr::null_mut(), id);
                                }
                                let list = wanted.lock().map(|w| w.clone()).unwrap_or_default();
                                let mut failed = Vec::new();
                                for (id, hk) in list {
                                    if RegisterHotKey(std::ptr::null_mut(), id, hk.mods | MOD_NOREPEAT, hk.vk) != 0 {
                                        active.push(id);
                                    } else {
                                        failed.push(hk.to_string());
                                    }
                                }
                                if !failed.is_empty() {
                                    on_failed(failed);
                                }
                            }
                        }
                        for id in active {
                            UnregisterHotKey(std::ptr::null_mut(), id);
                        }
                    }
                })
                .expect("spawning the hotkey thread");
            let tid = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or(0);
            Self { tid, pending }
        }

        pub fn register(&self, keys: Vec<(i32, Hotkey)>) {
            if let Ok(mut p) = self.pending.lock() {
                *p = keys;
            }
            // SAFETY: posting to our own thread id; a stale id just fails.
            unsafe {
                PostThreadMessageW(self.tid, WM_UPDATE, 0, 0);
            }
        }

        pub fn stop(&self) {
            // SAFETY: as above.
            unsafe {
                PostThreadMessageW(self.tid, WM_QUIT, 0, 0);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use crate::keys::Hotkey;

    /// Global hotkeys are Windows-only; elsewhere registering them does nothing.
    pub struct Thread;

    #[expect(clippy::unused_self, reason = "same signatures as the Windows version")]
    impl Thread {
        pub fn spawn(_on_press: Box<dyn Fn(i32) + Send>, _on_failed: super::OnFailed) -> Self {
            Self
        }
        pub fn register(&self, _keys: Vec<(i32, Hotkey)>) {}
        pub fn stop(&self) {}
    }
}
