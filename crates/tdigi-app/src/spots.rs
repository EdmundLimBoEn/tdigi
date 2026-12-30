use std::sync::{Arc, Mutex};
use tdigi_core::{
    Cancel,
    cluster::{Event, Login, Message, Recent},
};

#[derive(Default)]
pub struct Feed {
    login: Option<Login>,
    cancel: Cancel,
    pub state: Arc<Mutex<State>>,
}

#[derive(Default)]
pub struct State {
    pub revision: u64,
    pub status: &'static str,
    pub error: Option<String>,
    pub recent: Recent,
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Feed {
    pub fn configure(&mut self, login: Option<Login>) {
        if self.login == login {
            return;
        }
        self.cancel.cancel();
        self.login = login.clone();
        let revision = self.state.lock().unwrap().revision + 1;
        self.state = Arc::new(Mutex::new(State {
            revision,
            status: if login.is_some() { "Connecting" } else { "Off" },
            ..Default::default()
        }));
        let Some(login) = login else { return };
        self.cancel = Cancel::new();
        let cancel = self.cancel.clone();
        let state = self.state.clone();
        std::thread::spawn(move || {
            login.run(&cancel, |event| {
                let mut state = state.lock().unwrap();
                state.error = None;
                match event {
                    Event::Connecting => state.status = "Connecting",
                    Event::Online => state.status = "Connected",
                    Event::Retry(error) => {
                        state.status = "Reconnecting";
                        state.error = Some(error);
                    }
                    Event::Message(Message::Spot(spot)) => state.recent.push(spot),
                    Event::Message(_) => return,
                }
                state.revision += 1;
            })
        });
    }
}
