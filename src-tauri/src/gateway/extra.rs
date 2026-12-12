//! The endpoints a provider serves beside its chat models, and what a request
//! of one needs of its provider: Codex's images, and Gemini's embeddings,
//! files, uploads and cached contents. Each is a call of an ability
//! (`super::ability`): a provider set not to have it is never asked, and no
//! list of chat models stands in the way of a model that answers there.
use super::{ability::Needs, gemini, model::Ability, provider_protocol::Protocol, ClientId};
use crate::usage::model::Operation;

/// Whether `path` is one of OpenAI's image endpoints, which Codex's image
/// tool calls: a generation, or an edit of images it is given.
fn images(path: &str) -> bool {
    matches!(
        path.trim_end_matches('/'),
        "/v1/images/generations" | "/v1/images/edits"
    )
}

/// Whether a request of `client` at `path` is in Gemini's protocol, as the
/// gateway routes it.
fn gemini_request(client: ClientId, path: &str) -> bool {
    if client == ClientId::Pi {
        Protocol::GeminiNative.accepts_pi(path)
    } else {
        gemini::request(client, path)
    }
}

/// What a request at `path` is counted as when it is a call of a model at an
/// endpoint of its own, and not a conversation: images made or edited, or
/// contents embedded. Both are priced by the model's own tokens.
pub(super) fn operation(client: ClientId, path: &str) -> Option<Operation> {
    if client == ClientId::Codex && images(path) {
        Some(Operation::ImageGeneration)
    } else if gemini_request(client, path) && gemini::embedding(path).is_some() {
        Some(Operation::Embedding)
    } else {
        None
    }
}

/// Whether a request counted as `operation` is a call of a model at an
/// endpoint beside the chat ones (`super::routing::Requirement::Endpoint`).
pub(super) fn endpoint(operation: Operation) -> bool {
    matches!(operation, Operation::ImageGeneration | Operation::Embedding)
}

/// `needs`, with what a request of `client` at `path` needs besides: the
/// ability that serves the endpoint it asks for.
pub(super) fn needs(client: ClientId, path: &str, needs: Needs) -> Needs {
    let ability = match operation(client, path) {
        Some(Operation::ImageGeneration) => Some(Ability::Images),
        Some(Operation::Embedding) => Some(Ability::Embeddings),
        _ if !gemini_request(client, path) => None,
        _ if gemini::upload(path) => Some(Ability::Files),
        _ => match gemini::kept(path) {
            Some((gemini::Kept::Files, _)) => Some(Ability::Files),
            Some((gemini::Kept::CachedContents, _)) => Some(Ability::CachedContents),
            None => None,
        },
    };
    ability.map_or(needs, |ability| needs.with(ability))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_endpoint_needs_its_own_ability_and_a_conversation_none() {
        let of = |client, path| needs(client, path, Needs::NONE);
        assert_eq!(
            of(ClientId::Codex, "/v1/images/generations"),
            Needs::of(&[Ability::Images])
        );
        assert_eq!(
            of(ClientId::Codex, "/v1/images/edits"),
            Needs::of(&[Ability::Images])
        );
        for client in [ClientId::Agy, ClientId::Pi] {
            assert_eq!(
                of(client, "/v1beta/models/m:embedContent"),
                Needs::of(&[Ability::Embeddings])
            );
            assert_eq!(
                of(client, "/v1beta/models/m:batchEmbedContents"),
                Needs::of(&[Ability::Embeddings])
            );
            assert_eq!(of(client, "/v1beta/files"), Needs::of(&[Ability::Files]));
            assert_eq!(
                of(client, "/upload/v1beta/files"),
                Needs::of(&[Ability::Files])
            );
            assert_eq!(
                of(client, "/v1beta/cachedContents/fixture"),
                Needs::of(&[Ability::CachedContents])
            );
            assert_eq!(of(client, "/v1beta/models/m:generateContent"), Needs::NONE);
        }
        // Another client's paths of the same name are none of these.
        assert_eq!(of(ClientId::Claude, "/v1/images/generations"), Needs::NONE);
        assert_eq!(of(ClientId::Codex, "/v1/files"), Needs::NONE);
        assert_eq!(of(ClientId::Pi, "/v1/files"), Needs::NONE);
        assert_eq!(of(ClientId::Codex, "/v1/responses"), Needs::NONE);
        // What the request already needs stays.
        assert_eq!(
            needs(
                ClientId::Codex,
                "/v1/images/edits",
                Needs::of(&[Ability::HostedSearch])
            ),
            Needs::of(&[Ability::HostedSearch, Ability::Images])
        );
        assert_eq!(
            operation(ClientId::Codex, "/v1/images/generations"),
            Some(Operation::ImageGeneration)
        );
        assert_eq!(
            operation(ClientId::Agy, "/v1/models/m:embedContent"),
            Some(Operation::Embedding)
        );
        assert_eq!(
            operation(ClientId::Agy, "/v1beta/models/m:countTokens"),
            None
        );
        assert!(endpoint(Operation::Embedding) && !endpoint(Operation::Model));
    }
}
