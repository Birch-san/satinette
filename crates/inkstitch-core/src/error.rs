use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    /// A problem with one object that the user can fix (bad geometry, missing
    /// rails, …). Carries the object's id so a front end can point at it.
    #[error("{label}: {message}")]
    Element { id: String, label: String, message: String },
    #[error("geometry kernel error: {0}")]
    Geometry(#[from] geos::Error),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;
