# Player skins and capes

A player's skin, cape and elytra are named by the signed `textures` property of their
game profile (authlib's `GameProfile`). A profile has its UUID, name and the properties
the session server sent at login; `GameProfile::textures()` decodes the `textures`
property once and answers the parts:

- `skin`, `cape` and `elytra`: `PlayerTexture { url, hash }` each, `None` when the
  profile has none. `hash` is the last path segment of the texture URL, which is what
  the texture CDN keys it by.
- `model`: `SkinModel::Classic` or `SkinModel::Slim`, from `textures.SKIN.metadata.model`.
- `signed`: whether the `textures` property carried a session-server signature. The
  raw property (value and signature) stays on `GameProfile.properties` for a mod that
  verifies it itself.

{{#include ../../../examples/src/player_textures.rs:textures}}

`GameProfile::textures()` answers `None` for an offline-mode profile (no properties), a
property that is not base64 JSON, and one with no `textures` object. It reads no files
and makes no network request: a mod that fetches the URL itself keeps the signature for
its own verification.

## On a client

The player list carries each listed profile's `textures` property, and the game unpacks
it with the same rules as its own skin lookup. `ClientHost::client_player_skin(uuid)`
answers that unpacked result as `PlayerTextures`; `signed` is the signature state the
client judged, and the raw signature is not kept client-side. Get a player entity's UUID
with `Host::entity_uuid`. A profile the client has not seen, or one whose textures were
invalid, answers `None`.

## Mod-supplied skins

`ClientHost::client_set_player_skin(uuid, slim, rgba)` replaces the skin a profile is
drawn with: a 64x64 RGBA image, `64 * 64 * 4` bytes (the same layout as a vanilla skin),
and `slim` picks the narrow-armed model. The image goes into the client's skin atlas and
stays until `client_clear_player_skin(uuid)`, the player leaves the list, or the world
closes; at most 64 profiles hold a mod skin at once, and a wrong byte count or a full
budget answers `false`. Only the picture changes: the player list, entities and the
server keep their own skin.

`ClientHost::client_set_player_cape(uuid, rgba)` does the same for the cape with a 64x32
RGBA image (`64 * 32 * 4` bytes), stored in the top half of a slot; the 64-profile budget
is shared with skins, and `client_clear_player_cape(uuid)` drops it again. Elytra
textures are not exposed yet: the renderer has no elytra texture override, so an elytra
wing keeps the listed texture.
