use cw_iq::IqError;

/// What can go wrong in a [`crate::SkimSet`].
#[derive(Debug, thiserror::Error)]
pub enum SkimError {
    /// The settings cannot be used.
    #[error("invalid configuration: {0}")]
    Config(String),
    /// There is no band with this number.
    #[error("no band number {0}")]
    UnknownBand(usize),
    /// The band was ended ([`crate::SkimSet::end`]): it takes no more data.
    #[error("band {0} has ended")]
    Ended(usize),
    /// The queue of the band is full; nothing was taken. Call [`crate::SkimSet::step`] (or
    /// [`crate::SkimSet::step_live`]) and push again, or drop the frames and record them with [`crate::SkimSet::gap`].
    #[error("the queue of band {band} is full ({queued_s:.1} s wait already)")]
    QueueFull {
        /// Number of the band.
        band: usize,
        /// Seconds of the stream waiting.
        queued_s: f64,
    },
    /// The band reported an error.
    #[error(transparent)]
    Iq(#[from] IqError),
}
