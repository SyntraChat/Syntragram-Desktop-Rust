#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureStatus {
    Off,
    Excluded,
    Unsupported,
    Unverified,
}

pub trait CaptureBackend {
    fn apply(&self, excluded: bool) -> CaptureStatus;
}

pub struct CaptureController<B> {
    backend: B,
    status: CaptureStatus,
}

impl<B: CaptureBackend> CaptureController<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            status: CaptureStatus::Off,
        }
    }

    pub fn toggle(&mut self) -> CaptureStatus {
        self.status = match self.status {
            CaptureStatus::Off => self.backend.apply(true),
            CaptureStatus::Excluded | CaptureStatus::Unverified => self.backend.apply(false),
            CaptureStatus::Unsupported => CaptureStatus::Off,
        };
        self.status
    }

    pub fn restore(&mut self) {
        if matches!(
            self.status,
            CaptureStatus::Excluded | CaptureStatus::Unverified
        ) {
            self.status = self.backend.apply(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Fake {
        excluded: Cell<bool>,
        fails: bool,
    }

    impl CaptureBackend for Fake {
        fn apply(&self, excluded: bool) -> CaptureStatus {
            self.excluded.set(excluded);
            match (excluded, self.fails) {
                (true, false) => CaptureStatus::Excluded,
                (true, true) => CaptureStatus::Unverified,
                (false, _) => CaptureStatus::Off,
            }
        }
    }

    #[test]
    fn enable_disable_and_restore() {
        let mut controller = CaptureController::new(Fake {
            excluded: Cell::new(false),
            fails: false,
        });
        assert_eq!(controller.toggle(), CaptureStatus::Excluded);
        assert!(controller.backend.excluded.get());
        assert_eq!(controller.toggle(), CaptureStatus::Off);
        assert_eq!(controller.toggle(), CaptureStatus::Excluded);
        controller.restore();
        assert!(!controller.backend.excluded.get());
    }

    #[test]
    fn unsupported_streamer_request_can_be_turned_off() {
        struct Unsupported;
        impl CaptureBackend for Unsupported {
            fn apply(&self, _: bool) -> CaptureStatus {
                CaptureStatus::Unsupported
            }
        }
        let mut controller = CaptureController::new(Unsupported);
        assert_eq!(controller.toggle(), CaptureStatus::Unsupported);
        assert_eq!(controller.toggle(), CaptureStatus::Off);
    }

    #[test]
    fn verification_failure_can_be_cleared() {
        let mut controller = CaptureController::new(Fake {
            excluded: Cell::new(false),
            fails: true,
        });
        assert_eq!(controller.toggle(), CaptureStatus::Unverified);
        assert_eq!(controller.toggle(), CaptureStatus::Off);
    }
}
