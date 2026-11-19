//! Where Raag plays: output devices and channels.

use super::*;

impl Ctx {
    // ---------- audio output ----------

    /// Play through this output from now on (remembered).
    pub fn set_output(self: &Rc<Self>, o: &crate::audio::Output) {
        self.prefs.set_string("audio-device", &o.node);
        self.player.set_output(Some(&o.node));
        self.ui().sidebar.set_output(&o.name, o.kind.icon());
    }

    /// Which of `outputs` Raag plays through: the one picked, if it's
    /// there, else the system default.
    pub fn current_output(&self, outputs: &[crate::audio::Output]) -> Option<usize> {
        let picked = self.prefs.string("audio-device");
        outputs
            .iter()
            .position(|o| !picked.is_empty() && o.node == picked)
            .or_else(|| outputs.iter().position(|o| o.default))
    }

    /// A fresh device list: keep "Playing on" in the sidebar right.
    pub fn note_outputs(&self, outputs: &[crate::audio::Output]) {
        self.last_output_check.set(now());
        match self.current_output(outputs).and_then(|i| outputs.get(i)) {
            Some(o) => self.ui().sidebar.set_output(&o.name, o.kind.icon()),
            None => self.ui().sidebar.set_output("System default", "speaker"),
        }
    }

    /// Look the outputs up in the background (startup, coming back to the
    /// window: headphones may have come or gone).
    pub fn refresh_output(self: &Rc<Self>) {
        if now() - self.last_output_check.get() < 15 {
            return;
        }
        self.last_output_check.set(now());
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(crate::audio::outputs());
        });
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            if let Ok(outputs) = rx.recv().await {
                ctx.note_outputs(&outputs);
            }
        });
    }

    pub fn set_mono(&self, on: bool) {
        self.set_pref_bool("audio.mono", on);
        self.player.set_mono(on);
    }

    pub fn set_balance(&self, v: f64) {
        self.prefs
            .set_double("audio-balance", (v * 100.0).round() / 100.0);
        self.player.set_balance(v);
    }
}
