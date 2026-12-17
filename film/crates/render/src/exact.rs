//! Sources for pictures that are written out.

use kinema_film_media::SharedSource;
use kinema_film_project::ItemId;

use crate::SourceProvider;

/// A [`SourceProvider`] whose sources decode every picture exactly
/// ([`kinema_film_media::exact_source`]): what an export, a proxy, a render preview or an exported
/// frame is rendered from. A decoder registered with a tolerance (#6446)
/// plays the file and never supplies a picture that is written out.
pub struct ExactSources<'a>(pub &'a dyn SourceProvider);

impl SourceProvider for ExactSources<'_> {
    fn source(&self, item: ItemId) -> Option<SharedSource> {
        self.0.source(item).map(kinema_film_media::exact_source)
    }
}
