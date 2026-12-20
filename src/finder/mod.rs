//! Finding a file to open: reading folders ([`scan`]) and choosing among the
//! files by what is typed ([`rank`]), and searching inside them ([`text`]).
//! Nothing here draws.

pub mod rank;
pub mod scan;
pub mod text;
