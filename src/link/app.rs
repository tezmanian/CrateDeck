//! Link in the app: start, settings, state for display.

impl crate::app::CrateDeckApp {
    /// Per frame: start the Link adapter and hand it the settings.
    #[cfg(has_link)]
    pub fn link_tick(&mut self) {
        use super::sync;
        if self.demo_mode {
            return;
        }
        if self.link.is_none() && self.cfg.sync.link_enabled {
            self.link = Some(sync::LinkSync::start(
                self.engine.shared.clone(),
                self.engine.controller(),
            ));
        }
        let s = &self.cfg.sync;
        let latency = self
            .engine
            .output()
            .map(|o| f64::from(o.latency_ms()))
            .unwrap_or(0.0)
            + s.clock_latency_ms;
        if let Some(l) = &self.link {
            l.set_config(sync::LinkConfig {
                enabled: s.link_enabled,
                quantum: s.link_quantum,
                start_stop: s.link_start_stop,
                link_as_master: s.link_as_master,
                latency_ms: latency,
            });
        }
    }

    /// Without Link in the build there is nothing to do.
    #[cfg(not(has_link))]
    pub fn link_tick(&mut self) {}

    /// Stop the adapter (Link goes off).
    #[cfg(has_link)]
    pub fn stop_link(&mut self) {
        if let Some(l) = self.link.take() {
            l.stop();
        }
    }

    /// Without Link in the build there is nothing to do.
    #[cfg(not(has_link))]
    pub fn stop_link(&mut self) {}

    /// State for the display (`None`: Link is off).
    #[cfg(has_link)]
    pub fn link_status(&self) -> Option<super::sync::LinkStatus> {
        self.link.as_ref().map(|l| l.status()).filter(|s| s.enabled)
    }
}
