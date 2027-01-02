# Feature status

| Area | Current increment |
| --- | --- |
| Native desktop | Resizable Slint UI with separate offline demo and live Telegram views, keyboard focus, Ctrl+K search and F9/F10 capture shortcut. |
| Demo transport | Local, bounded and deterministic. Requires neither a network nor an account. |
| Appearance | OLED, dark and light palettes, accent presets and custom hex with contrast adjustment, comfortable or compact density, four text sizes, and demo details visibility. Versioned preferences persist by settings scope and apply to both live and demo views. Ctrl+, opens the appearance page. Keyboard controls and a confirmation support resetting appearance. |
| Live authorization | TDLib 1.8.72 JSON, explicit path selection and a local runtime check, separate launcher credential diagnosis, phone, email verification when requested, code and 2FA for existing accounts, status and explicit logout. The offline fixture uses the real FFI boundary without contacting Telegram. |
| Live chat navigation | Inbox, Archive, read-only server folders, pin/unpin and archive/unarchive in Inbox or Archive, unread counts, worker-side title and preview search over loaded chats, and independent local and TDLib paging. The session catalog holds up to 4,096 chats and the UI shows up to 80 at a time. Folder switching preserves the open conversation and draft. Chat order comes from TDLib. |
| Private folder creation | Eligible saved profiles can review and create a private folder for one loaded chat. TDLib confirms its local configuration. Editing and sharing existing folders stay unavailable. |
| Account chat search | Explicit TDLib lookup of known Inbox and Archive chats with separate server results, capped at eight. Query edits and cancellation discard stale replies. |
| Basic group creation | Saved profiles can select existing personal contacts, review the title and membership list, and explicitly create a Telegram basic group. Partial and uncertain outcomes are shown without following up or retrying. |
| Add existing contacts to a group | Reviewed basic-group single addition and supergroup batches for authorized owners and administrators. Checks exact membership and invite rights before writing. Existing contacts are skipped, partial and ambiguous outcomes are reported, and the active conversation and draft stay in place. |
| Chat details and member browsing | TDLib reports roles, counts and posting permissions for eligible basic groups, supergroups and channels. Explicit, bounded roster browsing respects membership and server access flags. Mute and Unmute reuse existing chat controls.
| Remove a regular group member | An eligible saved profile can review and confirm one member’s removal from an ordinary supergroup. TDLib rechecks the acting account and selected member and verifies membership after submission. Unknown or partial outcomes stop additional removals in the current session. Live Telegram behavior remains unverified. | |
| Conversation search | Opt-in TDLib search with bounded cursor paging, chat and forum topic routing, cancel, and a loaded-message offline fallback. Separate result context preserves the draft and conversation position. Protected content is excluded and spoilers stay masked. |
| Chat options | Explicit unread marker from the chat list or the active chat, eight-hour mute, unmute, inherited mute, and hide or inherit Telegram notification previews. |
| Desktop notifications | Linux freedesktop delivery and a WinRT backend for registered Windows MSIX launches. Alerts default to off with a separate preview opt-in. Both backends apply focus, Streamer, mute and preview rules. Windows delivery still requires runtime testing. Forum topics and macOS delivery are outside this increment. |
| Live history | Paged text history, in-memory drafts, focused-window read reporting, and incoming, edited and deleted updates. Scroll anchoring uses the distance from the bottom when older rows are inserted. Supported content types show either text or a clear placeholder. |
| Live message operations | Text send, reply, edit, and confirmed deletion with TDLib message properties. Displays sending, sent, read, and failed states and reconciles server message IDs. Live Telegram interoperation remains unverified. |
| Message presentation | UTF-16-aware code and preformatted spans, explicit spoiler reveal, and copy-only HTTP(S) links. Search, previews and reply quotes mask spoilers. Other styles use plain text. |
| Reactions | Standard emoji counts and own state from TDLib. Explicit, eligibility-checked add and remove actions wait for Telegram updates. |
| Pinned messages | Newest-pin banner, masked context view with draft and viewport restoration, and confirmed private-chat text pin and unpin where TDLib reports permission. Group and channel pins are read-only. |
| Forwarding | One eligible text or common media message, including from a readable channel or non-forum supergroup. Supported destinations are loaded regular-user private chats, basic groups, and ordinary supergroups with confirmed regular membership and permission for that content type. The user selects and confirms the destination. Success follows TDLib delivery confirmation. |
| QR sign-in | Explicit Linux temporary QR sign-in using a private tmpfs database. TDLib supplies refreshed codes. Streamer mode and session transitions clear the displayed code. Saved profiles use phone login. |
| Streamer mode | Existing Windows capture-exclusion backend and fake-backend transitions. Linux and macOS show the minimize fallback. Actual Windows and OBS behavior still requires manual testing. |
| Account profiles | Separate encrypted TDLib directories with per-profile preferences and exclusive local locks. Profiles unlock using a user-held 32-byte key. Switching disconnects the active profile first. Drafts are session-local in memory. |
| Media transfers | Explicit document sends and saves, and photo sending with a local PNG or JPEG preview, optional caption and confirmed destination. Uploads use a private staging area. Voice notes and audio show duration and offer explicit save and cancel. Downloads use a bounded cache, and a viewer can open the most recently saved supported image. Downloads are disabled for protected and ephemeral content. |
| Voice recording | Linux and Windows x64 record up to 60 seconds of mono PCM with SDL2, encode Ogg/Opus with libsndfile, and require separate review and send. Focus, recipient, and Streamer changes discard unsent recordings. Synthetic capture and native encoding are covered on Linux. Windows audio runtime loading, hardware capture, and permissions still need manual verification. |
| Saved video viewing | Linux and Windows x64 open explicitly saved eligible H.264 MP4 video and video notes in a managed FFplay window with optional AAC audio. It validates the local copy before opening and stops on context changes or Streamer activation. Windows runtime verification is pending. macOS retains video export. |
| Media and advanced chats | Inline thumbnails and playback, native file selection, folder editing, saved-profile QR login, topics, secret chats, rich formatting edits, custom and paid reactions, and global search remain planned. |
| Performance | Bounded background requests, chat and history models, incremental row updates, and software rendering. Catalog paging partitions matching chats and sorts only the requested page. Release startup, memory and large-history profiling remain open. |

## Media and profiles checkpoint verification

| Check | Result |
| --- | --- |
| Locked Linux build, Rust formatting and Clippy with warnings as errors | Passed |
| Workspace tests | 19 passed, including profile locking and isolation, safe file copies, cancellation, no overwrite, protected content, and existing messaging and capture transitions |
| Native transfer GUI with the offline TDLib fixture | Saved exact fixture bytes, showed 50% progress, canceled without creating an output file, sent a staged document, and showed the Linux F9 capture warning |
| Native profile GUI with the offline TDLib fixture | Created two isolated profiles, saved scoped preferences, switched between profiles, reopened the first, and logged it out while preserving the second |
| Windows target | Locked cross-target type check passed. The capture backend is unchanged. Windows and OBS runtime checks remain pending. |
| Telegram service | All session, authorization, and transfer tests used the local fixture. Real account encryption, reconnect, and network transfer behavior remain unverified. |

## Chat options increment verification

| Check | Result |
| --- | --- |
| Media and profiles checkpoint | Recovered all 35 files from the private source archive for commit `07828e72312fe18a74b50d96e60afd01ac37700f` and verified the recorded SHA-256. The archived report retains the previous native transfer, profile, and Windows checks. |
| Locked Linux build, formatting, Clippy, and workspace tests | Passed with 21 tests. New tests cover independent unread markers, complete notification settings, preservation of unrelated fields, and remaining mute duration. |
| Native GUI with the offline TDLib fixture | Verified mute, unmute, restoring defaults, hiding previews, setting and clearing the unread marker, and the Linux F9 capture warning. The fixture verifies preservation of custom sound and pinned-message notification settings. |
| Live Telegram and Windows capture | Live accounts and Windows OBS runtime behavior remain unverified. |

## Conversation search increment verification

| Check | Result |
| --- | --- |
| Input checkpoint | Recovered and checksum-verified all 35 files from the private chat-options archive for `4b7b178b39bd2bbc83db00d53bb3a5a4542de9f1`. |
| Locked Linux build, Rust formatting, Clippy, and workspace tests | Passed with 25 tests. Search tests cover overlapping pages, separate result context, stale and deleted results, failed-page retry, and Unicode-safe excerpts. |
| Offline native GUI | Found an older match on a second history page, opened its surrounding history, and returned to a pixel-identical conversation viewport with the draft intact. The same fixture exercised Ctrl+F, Escape, Ctrl+R, Ctrl+E, edit cancellation, and the Linux F9 capture warning. |
| Remaining validation | Live Telegram behavior, native desktop notifications, and Windows OBS runtime capture still require verification. |

## Appearance increment verification

| Check | Result |
| --- | --- |
| Locked Linux build, Rust formatting, Clippy, and workspace tests | Passed with 27 tests. Settings tests cover old-file defaults, scale validation and round trip, accent contrast adjustment, and preserving the streamer shortcut during reset. |
| Offline native demo GUI | Ctrl+, and keyboard navigation changed palette, accent, density and size. The settings survived restart. A custom accent triggered the contrast indicator. Escape returned to the conversation. Reset cancellation preserved the settings and confirmation restored appearance defaults while retaining F10. |
| Remaining validation | This increment used Linux X11 with a synthetic demo. Windows capture and live Telegram behavior remain unverified. System theme following, theme import/export, and per-chat themes remain planned. |

## Desktop notification increment verification

| Check | Result |
| --- | --- |
| Linux locked offline build, Rust formatting, Clippy, and workspace tests | Passed. All 31 tests passed, including notification eligibility, inherited mute and preview settings, expiry, queued-alert invalidation, and clearing unsupported capture state. |
| Native Slint GUI and isolated Linux notification service | An offline TDLib fixture drove real D-Bus Notify calls to a test service. It received a generic alert with previews off and an escaped synthetic excerpt after opting in. Disabled alerts, window focus, old and outgoing messages, duplicates, and Streamer mode produced no extra payloads. The alert and preview preferences were saved. |
| Remaining validation | Production notification daemon display and history, real Telegram behavior, and Windows capture runtime remain unverified. Windows and macOS notification backends are unavailable. |

## Chat folder increment verification

| Check | Result |
| --- | --- |
| Linux locked offline build, formatting, Clippy, and workspace tests | Passed. All 32 tests passed. The folder test covers server order, Inbox placement, distinct paging and end-of-list state, position removal, and keeping the active chat when switching or removing a folder. |
| Native offline TDLib fixture | Confirmed the ordered picker, Studio's two populated pages and end of list, and Inbox and Archive navigation. The original conversation and unsent draft stayed visible. |
| Remaining validation | Live Telegram folder behavior remains unverified. Custom folder editing and folder-specific pinning are outside this checkpoint. The catalog has a shared 400-chat session limit. |

## Large catalog increment verification

| Check | Result |
| --- | --- |
| Linux locked offline build, formatting, and workspace tests | Passed. All 33 tests passed. The large catalog test covers 525 entries, fixed-size pages, case-insensitive search, stale query and page requests, reorder updates, and keeping the conversation open across folders. |
| Native offline TDLib fixture | Loaded a 526-chat Inbox, advanced to a second local page, found the last chat with a new query, and switched between Inbox and Studio with the same search and draft. Studio correctly had no match. |
| Scope | Each session holds up to 4,096 catalog entries across all lists. At most 80 lightweight chat rows are projected per page. Search matches titles and latest previews in the selected list's loaded catalog. Live Telegram behavior remains unverified. |

## TDLib setup increment verification

| Check | Result |
| --- | --- |
| Locked offline Linux build, formatting, and workspace tests | Passed. All 36 tests passed, including explicit path precedence, filesystem validation, independent redacted credential checks, and the pinned runtime version. |
| Native Linux offline fixture | Connect reported missing and relative paths, showed separate credential hints, accepted an absolute path with spaces, and checked the runtime without creating a client. It rejected an incompatible version before creating a client. The supported fixture opened a synthetic session and showed **Open live chats**. |
| Remaining validation | Windows and macOS runtime loading and real Telegram authorization remain unverified. API credentials come from the launcher and the setup panel checks their format. |

## Message formatting increment verification

| Check | Result |
| --- | --- |
| Locked offline Linux build, Rust formatting, and workspace tests | Passed. All 40 tests passed. New tests cover UTF-16 offsets after an emoji, split surrogate ranges, overlapping and malformed spoilers, link validation, and spoiler masking in notification payloads. |
| Native offline fixture | Displayed code in a monospace face and masked the spoiler until explicit reveal. The X11 clipboard contained the exact HTTPS target after Copy link, and Copy text kept the spoiler masked after reveal. In-chat search returned no match for the concealed phrase. Returning to the conversation masked it again and preserved the unsent draft. |
| Scope | Code and preformatted spans are separate lines. HTTP(S) link targets are copy-only. Plain-text editing continues to work. Formatted edits and other entity styling are outside this increment. Live Telegram and Windows and macOS runtime behavior remain unverified. |

## Saved image preview increment verification

| Check | Result |
| --- | --- |
| Locked offline Linux build, Rust formatting, Clippy, and workspace tests | Passed. All 43 tests passed. New tests cover PNG and JPEG decoding, load and display dimensions, invalid and oversized input, and keeping preview state scoped to the selected attachment and session. |
| Native offline fixture | Explicitly saved a generated PNG document and rendered its pixels in the conversation window. Closing and reopening the viewer kept the unsent draft and produced just one synthetic download. A damaged PNG showed a recoverable error. |
| Scope | Preview is available for the session's most recently saved PNG or JPEG document. It is separate from Telegram photo messages, inline thumbnails, media playback, and previously saved files from other sessions. Live Telegram and Windows and macOS runtime behavior remain unverified. |

## Telegram photo message increment verification

| Check | Result |
| --- | --- |
| Locked offline Linux build, formatting, Clippy, and workspace tests | Passed. All 46 tests passed. New tests cover the selected Telegram file ID, rejecting unavailable and oversized variants, caption masking, withholding secret or unsavable media, and the photo download byte limit. |
| Native offline TDLib fixture | Selected a photo message, saved the expected JPEG variant in one explicit request, and displayed the saved pixels with a masked caption. A media-spoiler photo offered no save action. In-chat search matched the public caption and kept the text spoiler masked. The unsent draft survived. |
| Scope | Uses the largest suitable still image with a known size. Captions honor the above/below placement in the viewer. Progressive thumbnails, spoiler-covered photo downloads, motion playback, and live Telegram interoperation are outside this verification. |

## Message reactions increment verification

| Check | Result |
| --- | --- |
| Locked offline Linux build, Rust formatting, Clippy, and workspace tests | Passed. All 48 tests passed. New regressions cover eligibility, acknowledgments and updates in either order, stale replies, timed-out requests and rejection. |
| Native offline TDLib fixture | Displayed existing counts and chosen state, confirmed one explicit add and one explicit remove, and reported a rejected reaction without changing the draft or inventing a count. |
| Scope | The bubble shows up to six standard emoji reactions. The panel displays up to five choices and prioritizes your chosen reactions. Common emoji have text labels where the renderer lacks glyphs. Premium-only additions, custom emoji, paid reactions, and Saved Messages tags are outside this increment. Live Telegram behavior remains unverified. |

## Text forwarding increment verification

| Check | Result |
| --- | --- |
| Locked offline Linux build, Rust formatting, Clippy, and workspace tests | Passed. All 51 tests passed. Forwarding regressions cover current source and destination permissions, explicit selection, correlated delivery updates in either order, mismatched IDs, rejection, and timeout. |
| Native offline TDLib fixture | Selected a destination and verified that opening the picker and choosing a chat sent nothing. Confirming produced one synthetic delivery. A separate destination produced a rejection. The source conversation and its unsent draft stayed in place after both. |
| Scope | This verification covered one eligible text message to another loaded private chat or basic group in the active account. |

## Media forwarding checkpoint

The saved-profile workflow supports text, ordinary photo, document, video, audio, voice, and video-note messages. It validates content-specific destination permissions and confirms the destination by title and ID. An encrypted marker requires review at the destination after uncertain delivery. The synthetic fixture covers restrictions, mismatched acknowledgements, restart, and explicit recovery.

### Forum attachments

Saved profiles can send a staged document, photo, or H.264 MP4 into an explicitly selected, open forum topic. The topic requires regular membership, the account’s own sending identity, and permission for the attachment type. The encrypted delivery marker identifies the original topic, and review leaves that topic’s text draft intact.

## Telegram test-server mode verification

| Check | Result |
| --- | --- |
| Locked offline Linux build, formatting, Clippy, and workspace tests | Passed. All 55 tests passed. New regressions cover opt-in launch arguments, credentials with no cross-network fallback, distinct settings roots, and rejection of a Unix storage symlink to the production namespace. |
| Native offline TDLib fixture | The fixture checked the actual `use_test_dc` flag, selected credential ID, profile database path and cache namespace in both launch modes. The same alias created a fresh database in each. Each launch saved a different palette in its own profile settings. With only production credentials available, test startup showed the missing test credentials and never created a TDLib client. |
| Scope | Network selection is fixed until relaunch. The README documents a consenting tester’s live round trip. Telegram’s production and test services were both unexercised. Windows and macOS runtime behavior remain unverified. |

## Photo sending increment verification

| Check | Result |
| --- | --- |
| Locked offline Linux build, formatting, Clippy, and workspace tests | Passed. All 58 tests passed. New regressions cover JPEG normalization, photo limits, stale confirmations, chat changes, cancellation, caption length, and matching delivery updates and early failures. |
| Native offline TDLib fixture | A generated PNG preview and caption appeared in the chosen conversation. Preview and cancellation sent nothing. Explicit confirmation sent one staged JPEG and displayed confirmed delivery. A separate submission showed the fixture's rejection. The text draft remained after both outcomes. A separate text document still sent through the document path. |
| Scope | Single-photo uploads in chats that advertise photo permission. Input is selected through the existing absolute-path field. A submitted upload cannot be canceled in-app. Live Telegram transfers and Windows and macOS behavior remain unverified. |

## Voice note and audio export verification

| Check | Result |
| --- | --- |
| Locked offline Linux build, Rust formatting, Clippy, and workspace tests | Passed. All 62 tests passed. New regressions cover TDLib voice and audio metadata, masking audio captions, protected and ephemeral restrictions, stale file IDs, cancellation on chat protection, and bounds on exported bytes. |
| Native offline TDLib fixture | Exported a generated voice note byte-for-byte. The audio track showed progress and canceled without creating a destination. A selected protected voice note offered no save action. The composer draft remained in place and the fixture received no listened-state request. |
| Scope | Saves eligible native voice and audio attachments with known size up to 64 MiB. Playback, recording, and automatic opening are unavailable. Live Telegram and Windows and macOS behavior remain unverified. |

## Pinned-message increment verification

| Check | Result |
| --- | --- |
| Locked offline Linux build, Rust formatting, Clippy, and workspace tests | Passed. All 64 tests passed. New regressions cover stale reads after chat switches and pin updates, masked previews and context, permission checks, and rejection without an optimistic pin change. |
| Native offline TDLib fixture | Opened an older pin from the banner with its spoiler masked. Returning preserved the composer draft and every pixel of a sampled conversation viewport. Confirmation produced one pin and one unpin, with an updated banner after each. A separate server rejection was displayed. |
| Scope | Shows the newest pin returned by TDLib. Confirmed changes apply to eligible text messages in private chats. The full pinned-message list and group or channel mutations are outside this increment. Live Telegram and Windows and macOS behavior remain unverified. |

## Catalog paging performance

The worker used to sort every matching chat whenever a catalog update invalidated the current page. It now partitions the same matches at the requested page boundaries and sorts at most 80 rows by the same TDLib order and chat ID. Filtering, counts and offset clamping use the original rules. The temporary match buffer contains at most 4,096 entries, and history and Slint rendering still use their existing update paths.

The release fixture uses 4,096 synthetic chats and 24 chat mutations per refresh. Each mutation changes status, last-message and position data. Timings are medians of seven samples of 240 refreshes per case, in microseconds per refresh, on the Linux cloud computer with a virtual AMD EPYC 7763 CPU. The baseline is local commit `b4586367b9b3c02f61548befd7d73ba9dc71c447` with the same timing fixture. The run measures the catalog worker's update and page construction, separate from TDLib, Slint paint, and end-to-end input latency.

| Catalog page | Baseline | Page-only sort | Median decrease |
| --- | ---: | ---: | ---: |
| First | 309.7 | 184.5 | 40% |
| Middle | 328.5 | 202.4 | 38% |
| Last, clamped | 308.6 | 181.1 | 41% |
| Filtered middle | 413.9 | 357.6 | 14% |

Run the timing fixture with `cargo test -p syntragram-core --release --locked --offline --test catalog_perf -- --ignored --nocapture`. Use the same fixture file on the baseline revision for comparison. The regular workspace suite checks partial paging against a full-sort reference with tied orders, per-list membership, filtering, position changes and out-of-range offsets.

## Account chat search verification

| Check | Result |
| --- | --- |
| Locked offline Linux build, formatting, Clippy, and workspace tests | Passed. All 67 tests passed. New regressions cover explicit requests, deduplication, ignoring canceled or stale replies, sanitized rate-limit errors, filtering unsupported results, and opening a result at the catalog limit. |
| Native offline TDLib fixture | Typing issued no server search. **Search Telegram** returned a known Archive chat absent from the loaded list. Opening it and returning preserved the prior chat’s unsent draft. A separate query showed the synthetic rate-limit message. |
| Scope | The view shows up to eight supported Inbox and Archive results. No public discovery or pagination. Live Telegram and Windows and macOS runtime behavior remain unverified. |

## Windows notification backend verification

| Check | Result |
| --- | --- |
| Locked offline Linux build, formatting, Clippy and workspace tests | Passed. All 69 regular tests passed. The catalog timing benchmark remains opt-in. |
| Windows x64 cross-target check | `cargo check --workspace --all-targets --target x86_64-pc-windows-msvc --locked --offline` passed on Linux, including the existing capture-affinity code. This check does not run the application on Windows. |
| Offline notification regressions | The package-identity and operating-system status gates are covered. The toast payload test verifies that preview characters stay in a text node. The existing opt-in, focus, Streamer, mute, preview, and expiry tests remain in the suite. |
| Runtime scope | The Windows backend requires a registered MSIX app identity and uses the existing notification worker. An MSIX installer, observed Windows toasts and OBS capture remain outside this checkpoint. See [Windows notification setup](WINDOWS_NOTIFICATIONS.md) for the manual fixture procedure. |

## Private Linux preview verification

| Check | Result |
| --- | --- |
| Locked Linux release build, formatting, Clippy and workspace tests | Passed. All 69 regular tests passed. The catalog timing benchmark remains opt-in. |
| Portable archive | Two packaging runs produced identical bytes for the same stripped executable. The 609 archive members were verified, including executable permissions, the desktop entry and license notices. The executable uses glibc 2.39 symbols. Its system dependencies resolved on Debian 13. |
| Offline native launch | The extracted executable opened on a private X11 display from a directory containing spaces. The demo sent a synthetic local message. **About** displayed the `AboutSlint` attribution and a separate `--test-dc` launch displayed **TEST SERVER**. The desktop entry passed validation and per-user installation into a temporary XDG directory. |
| Scope | The archive omits TDLib, system runtime libraries and session data. No Telegram account or service was used. The Windows MSIX instructions remain in the source tree. Windows packaging, signing and runtime were outside this checkpoint. |

## Windows packaging recipe verification

| Check | Result |
| --- | --- |
| Synthetic packaging tests | Four tests passed. They check the x64 PE header gate, repeatable ZIP layout and no-overwrite behavior, MSIX identity and icon staging, and publisher and version validation. |
| Dependency notices | The Windows notice collector resolved 463 dependency notice entries. The existing Linux recipe produced the same archive bytes as the previous checkpoint using the same executable and archive timestamp. |
| Rust checks | Linux formatting, strict Clippy and locked offline workspace tests passed. The Windows x64 MSVC cross-target type check passed on Linux. |
| Windows runtime | PowerShell execution, executable linking, MakeAppx validation, signing, installation, toast delivery and OBS capture remain unverified. See the [Windows packaging recipe and manual checks](WINDOWS_PREVIEW.md). |
