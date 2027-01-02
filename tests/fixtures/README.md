# Offline native fixture

`mock_tdjson.rs` is a test-only Rust shared library with a subset of the pinned TDLib JSON ABI. It returns synthetic authorization and message updates and has no network path. Use it only with the offline smoke workflow.

From the workspace root on Linux, after `cargo build --locked`:

```sh
fixture_dir="$(mktemp -d)"
serde_rlib="$(find target/debug/deps -name 'libserde_json-*.rlib' -print -quit)"
rustc --edition 2024 --crate-type cdylib -L dependency=target/debug/deps \
  --extern "serde_json=$serde_rlib" tests/fixtures/mock_tdjson.rs \
  -o "$fixture_dir/libsyntragram_fixture.so"
SYNTRAGRAM_TDJSON="$fixture_dir/libsyntragram_fixture.so" \
  SYNTRAGRAM_API_ID=1 SYNTRAGRAM_API_HASH=00000000000000000000000000000000 \
  XDG_CONFIG_HOME="$fixture_dir/config" cargo run --locked
```

Use the Connect tab to start the fixture, then open Live and select **Offline fixture studio**. The fixture includes downloadable documents. Saving `offline-fixture.txt` writes synthetic bytes to the path you enter. Saving `cancel-fixture.txt` deliberately pauses so you can exercise cancel. To send, attach an expendable, non-sensitive local text fixture. The fixture never contacts Telegram.

For profile switching, use the same isolated `XDG_CONFIG_HOME` and choose **New profile** for aliases `test-one` and `test-two`, confirm backup, and enter the same dummy fixture key twice such as `AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=`. Disconnect to switch. The fixture creates a harmless marker in the database directory and reports when the same profile reopens; the real TDLib encryption and resume remain manual verification areas. Exercise history visibility and paging, then send a synthetic message. Selecting a message displays actions after the fixture returns its permission flags. The fixture values above are placeholders used only for this local library. The in-process transport unit test runs with `cargo test --workspace --locked` and needs no display.

Open **Chat options** in the fixture conversation to exercise mute, unread markers and notification previews. The fixture returns the resulting Telegram-style updates and rejects requests that lose its unrelated custom sound or pin notification setting.


For desktop notification checks, start the offline fixture with `SYNTRAGRAM_FIXTURE_ALERT` pointing at a temporary file. Once the fixture is ready and the chat list is loaded, write a JSON object such as `{"id":1001}` to the file. The fixture consumes it and emits one timestamped synthetic incoming message. Optional `"age":60` and `"outgoing":true` exercise suppression. Use a separate Linux session bus with a test notification service that implements `org.freedesktop.Notifications.Notify` to inspect the payload without involving the system notification history.

In Live, open the chat-list picker. The fixture places **Studio** before **Inbox**, followed by **Reading** and **Archive**. **Studio** loads **Design review** on its first page and **Release notes** on its second. A further request returns end of list. The Inbox fixture conversation stays open when selecting a different list.

Set `SYNTRAGRAM_FIXTURE_LARGE_CATALOG=1` to add 525 synthetic Inbox rows. Search for **Rare catalog beacon** to find the last one without navigating the preceding local pages. The normal fixture conversation and folder rows remain available.


To exercise Connect diagnostics, use **Check runtime** with the fixture before **Start TDLib**. Set `SYNTRAGRAM_FIXTURE_VERSION=1.8.71` for the incompatible response. Set `SYNTRAGRAM_FIXTURE_CLIENT_MARKER` to a path in your test directory to observe client creation. The check and an incompatible start leave the marker absent. A supported start creates it without contacting Telegram.

Set `SYNTRAGRAM_FIXTURE_FORMATTED=1` to add a synthetic message with an emoji, a monospace code span, a safe example link and a masked spoiler. Select it to exercise spoiler reveal and clipboard copy. Search and reply previews keep the spoiler masked.

Set `SYNTRAGRAM_FIXTURE_IMAGE` to a generated PNG on your test machine to add **fixture-preview.png** to the offline history. Save the document to a temporary path, then select **View image**. The fixture logs its synthetic download so you can verify that reopening the preview does not issue another request.

Set `SYNTRAGRAM_FIXTURE_PHOTO` to a synthetic 720 × 406 JPEG to exercise an actual TDLib-shaped photo message. **Save photo** should request fixture file 85 and **View image** should reopen the saved bytes. The larger alternatives are oversized or unavailable. The adjacent photo spoiler has no save action. The public caption text **Cloud garden** is searchable and its text spoiler stays masked in search results.

Set `SYNTRAGRAM_FIXTURE_REACTIONS=1` and select **Cloud history entry 47** to test reactions. The fixture shows Love as chosen, allows adding and removing Like, hides a Premium-only choice, and rejects Fire to exercise error handling.

Set `SYNTRAGRAM_FIXTURE_FORWARD=1` to try the forwarding picker from **Cloud history entry 47**. **Forward test inbox** acknowledges a synthetic forward, **Rejected fixture inbox** simulates a server refusal, and the read-only fixture is excluded.

## Network selection

Run the fixture with `SYNTRAGRAM_FIXTURE_EXPECT_NETWORK=test`, synthetic `SYNTRAGRAM_TEST_API_ID=43` and a synthetic 32-digit hexadecimal test hash, then pass `--test-dc` to Syntragram. For comparison, run without the argument with `SYNTRAGRAM_FIXTURE_EXPECT_NETWORK=production`, synthetic `SYNTRAGRAM_API_ID=17` and a synthetic production hash. Both runs can use the same temporary OS config root and profile alias. The fixture checks the received `use_test_dc` flag, expected API ID, database root and session cache prefix; it emits a local confirmation only after those checks. Point `SYNTRAGRAM_TDJSON` at the fixture library throughout. With only the production credential variables available, the test launcher should show missing test credentials and stop before sending TDLib parameters.

In **Offline fixture studio**, choose **Photo**, enter the absolute path to a generated PNG or JPEG, then choose **Preview photo**. The fixture logs nothing for preparation or cancellation. Add a synthetic caption and choose **Send photo**. The fixture checks the destination, input structure, nonzero dimensions, and staged JPEG signature before emitting matching pending and delivered messages. Caption `Reject fixture photo` returns a synthetic error. Try **Attach → Send file** with a local text fixture to exercise the separate document path.

For audio export testing, set `SYNTRAGRAM_FIXTURE_AUDIO` to a temporary directory containing a generated `voice.ogg` and `track.mp3` with silent audio. The fixture exposes a savable voice note (file 97), an audio track with a held download (file 98), and a protected voice note (file 99), near the latest messages in **Offline fixture studio**. Save the first and compare the result byte-for-byte, cancel the track at 50%, and confirm that the protected voice note has no save action. Saving does not mark a voice note as listened. On Linux, select the saved note and choose **Play saved audio** to exercise Pause, Resume, and Stop. The fixture records the resulting `openMessageContent` after playback starts. To test both real Opus and MP3 decoding and the native worker's playback lifecycle without a physical sound device, run `SYNTRAGRAM_SMOKE_AUDIO=1 sh tests/fixtures/release-smoke.sh`. This needs FFmpeg with libopus and libmp3lame and the system SDL2 and libsndfile codecs. It generates silence and uses SDL's dummy device. This opt-in route completes MP3 downloads for playback instead of holding them for the manual cancellation scenario.

Set `SYNTRAGRAM_FIXTURE_PINS=1` to load the older **Fixture release agenda** as the newest pin in **Offline fixture studio**. The banner and context mask its spoiler. Open it, return to the conversation, and check that its draft and viewport return. Select **Cloud history entry 47** to confirm pin and unpin. **Cloud history entry 46** exposes the action but the fixture rejects its mutation, exercising a server-side permission change.

Set `SYNTRAGRAM_FIXTURE_ACCOUNT_SEARCH=1` and type `Lighthouse` in **Find loaded chats**. Local typing finds nothing and never calls the fixture’s server search. **Search Telegram** returns **Remote lighthouse** from Archive, outside the loaded catalog. Open the result and return to the original chat to check its draft. Any other query simulates a server rate limit.

Set `SYNTRAGRAM_FIXTURE_MEMBER_ADD=1` in a saved offline profile. Open **Fixture volunteer group**, then **Details → Add members**. Search for `Add fixture` and select all three synthetic contacts. Review and confirm. The fixture checks the exact target and two eligible IDs, then reports one added, one failed, and one existing member. **Fixture local circle** tests a denied basic-group addition. The worker smoke runs with `SYNTRAGRAM_SMOKE_MEMBER_ADD=1`.

Set `SYNTRAGRAM_FIXTURE_GROUP_CREATE=1` and open a saved fixture profile. Choose **New group** in Live, find **Aster Orbit** and **Echo Harbor**, and select both. Review the title `Complete fixture group` or `Partial fixture group`, then explicitly create. The synthetic response reports all selected contacts added or one missing. Confirm the original chat and unsent draft remain visible. Use `SYNTRAGRAM_SMOKE_GROUP_CREATE=1 sh tests/fixtures/release-smoke.sh` for stale review, duplicate confirmations, and the response checks.

Set `SYNTRAGRAM_FIXTURE_CHAT_DETAILS=1` and open **Fixture neighborhood**, then **Details**. It reports 51 members and the current member role. **Browse members** and **More members** show a short synthetic roster with a duplicate and a former member filtered out, then stop at an empty page. **Fixture dispatch channel** should show the role but no member-browsing control. **Fixture book club** uses the basic-group roster and shows a restricted role. Return to the original group or toggle Streamer mode to check roster closure and draft preservation. Run `SYNTRAGRAM_SMOKE_CHAT_DETAILS=1 sh tests/fixtures/release-smoke.sh` for the matching offline worker checks.

Set `SYNTRAGRAM_FIXTURE_MESSAGE_SEARCH=1` for in-chat server search. In Connect, enable **Telegram message search** and start a session. In **Offline fixture studio**, choose **Find** and submit `Archive beacon` using **Search Telegram**. The first page shows one visible result and filters a protected match. Choose **More results**, open the older result, and return to the conversation with its original draft. `Denied fixture` exercises permission feedback. **Search loaded** with `synthetic` checks the loaded list. Toggle Streamer mode to close the pane. Run `SYNTRAGRAM_SMOKE_MESSAGE_SEARCH=1 sh tests/fixtures/release-smoke.sh` for the ABI regression, including the protected row, exact cursor, stale reply after Streamer mode, and preserved draft.

## Automated Linux worker smoke

After fetching the locked dependencies, run `sh tests/fixtures/release-smoke.sh` with Python 3 and the pinned Rust toolchain. The runner reuses the Cargo target directory, builds the fixture into a fresh temporary directory, and supplies isolated synthetic launcher values and configuration. It drives the actual TDLib worker through its native JSON ABI and does not require a display. The restart case holds an outgoing message without confirmation, disconnects, checks account isolation, reopens the profile, and counts synthetic requests before and after an explicitly authorized retry. The integration test is intentionally ignored by the ordinary Cargo run, which has no fixture library.

### Profile setup and recovery

In the offline GUI fixture, choose **Local profiles → Open saved**, enter a name that has never been used, and submit a synthetic key. Verify the missing-profile message. Switch to **New profile**, type the alias and the dummy fixture key twice, confirm it was saved, and create the profile. After the fixture authorizes it, disconnect and reopen it with **Open saved**. A different valid synthetic key should be refused while the profile remains listed and the lock is released.

The automated ABI smoke also tests attempts to recreate an existing alias, rejection before TDLib client creation for a wrong key or structurally damaged journal, unchanged encrypted bytes after refusal, and rejection by the fixture TDLib runtime for a legacy profile with no journal.

### Start a private chat

Open **Live → New chat → Show contacts** in the native offline fixture. Select **Echo Harbor** to see a synthetic permission refusal while the previous chat stays open. Select **Aster Orbit** to open an empty private conversation absent from Inbox. An inaccessible contact is filtered out. Search for **Aster** to narrow the results or **throttle** to simulate rate limiting. Verify that a draft in the original chat is still present when you return. The fixture does not connect to Telegram and the automated smoke checks that no message request is produced by the picker.

### Browse forum topics

Set `SYNTRAGRAM_FIXTURE_FORUM=1` in the native offline fixture and open **Community Workshop**. Choose **General** and check for **General forum fixture**. Return via **Topics**, choose **Design reviews**, and check for **Synthetic design conversation**. The second topic is marked closed. In a saved fixture profile, select the General message and use Reply to exercise topic text delivery. The automated worker smoke checks the exact TDLib reply and topic fields, ignores a mismatched delivery update, and confirms the closed topic’s draft stays separate.


## Attachment recovery

Run `SYNTRAGRAM_SMOKE_MEDIA=1 sh tests/fixtures/release-smoke.sh` to exercise explicit saved-profile document and photo sending, canceled and stale photo previews, wrong-topic and wrong-chat delivery updates, and restart with an interrupted attachment. The test checks that review leaves the text draft intact and sends no implicit retry. For a manual photo smoke, use a saved profile created for this synthetic runtime.

## Dedicated video sending

Run `SYNTRAGRAM_SMOKE_VIDEO_SEND=1 sh tests/fixtures/release-smoke.sh` with FFmpeg and FFprobe installed. It generates a short color pattern and silent AAC audio, then checks MP4 metadata review, changed and invalid files, cancellation, stale and wrong-chat confirmation, server rejection, exact TDLib video fields, delivery confirmation, and recovery after restart. The fixture verifies the exact staged bytes and checks that clearing the recovery warning sends no replacement message.

## Media forwarding

Run `SYNTRAGRAM_SMOKE_MEDIA_FORWARD=1 sh tests/fixtures/release-smoke.sh` to exercise forwarding by ID with synthetic Telegram messages. The worker fixture checks each supported type, content-specific permissions, protected and spoiler-covered sources, a bot with topics, a paid recipient, stale confirmation, and interrupted delivery review without retry. For a native smoke, set `SYNTRAGRAM_FIXTURE_FORWARD=1` and `SYNTRAGRAM_FIXTURE_MEDIA_FORWARD=1`, open a saved fixture profile, select **Document · synthetic.txt**, and forward it to **Forward test inbox**. The fixture has no media download or upload requirement for forwarding.

The same smoke exercises a photo from a read-only channel into a basic group and a photo from a read-only supergroup into an ordinary supergroup. It checks protected and nonforwardable posts, threaded messages, and blocked destinations including channels, forums, paid groups, former members, restricted members, and groups without photo permission. For the native check, open **Read-only fixture channel** and select its bottom photo. Forward it to **Writable fixture basic group** and confirm the visible fixture delivery.

## Video export

On Linux run `SYNTRAGRAM_SMOKE_VIDEO=1 sh tests/fixtures/release-smoke.sh` with FFmpeg installed. It creates two silent color clips and verifies byte-for-byte exports for a normal video and a video note in General. The fixture holds one download at 50% and sends a late completion when canceled. It checks that explicit cancel and changing the selected message leave no destination file. It also checks protected and spoiler-covered videos and rejects mismatched topic selection.

On Linux, set `SYNTRAGRAM_SMOKE_VIDEO_PLAYBACK=1` instead to also exercise the actual FFprobe and FFplay path with SDL dummy outputs. This checks explicit playback, exact file and topic matching, Streamer mode, and stopping when navigating out of a topic. It requires FFmpeg with libx264, FFprobe, and FFplay. Use `unshare -Urn -- sh tests/fixtures/release-smoke.sh` where user namespaces are available to isolate the fixture from the network.

## Windows portable audio smoke

Use a PowerShell session on a Windows x64 development machine with the locked Rust build prerequisites, FFmpeg with libopus and libmp3lame, and the trusted audio DLLs described in the [Windows preview guide](../../WINDOWS_PREVIEW.md#optional-portable-audio-playback). From the checkout, build the fixture and generate silence:

```powershell
$fixture = New-Item -ItemType Directory (Join-Path ([IO.Path]::GetTempPath()) ("syntragram-fixture-" + [Guid]::NewGuid()))
$messages = cargo build --locked --offline --message-format=json | ForEach-Object { $_ | ConvertFrom-Json }
if ($LASTEXITCODE) { throw "Syntragram build failed" }
$serde = $messages | Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'serde_json' } |
    ForEach-Object { $_.filenames } | Where-Object { $_ -like '*.rlib' } | Select-Object -First 1
if (!$serde) { throw "Missing serde_json runtime artifact" }
$deps = Split-Path $serde
$dll = Join-Path $fixture.FullName 'syntragram-fixture.dll'
rustc --edition 2024 --crate-type cdylib -L "dependency=$deps" --extern "serde_json=$serde" tests/fixtures/mock_tdjson.rs -o $dll
if ($LASTEXITCODE) { throw "Fixture build failed" }
ffmpeg -v error -f lavfi -i anullsrc=r=48000:cl=mono -t 6 -c:a libopus (Join-Path $fixture.FullName 'voice.ogg')
if ($LASTEXITCODE) { throw "Opus fixture generation failed" }
ffmpeg -v error -f lavfi -i anullsrc=r=44100:cl=stereo -t 6 -c:a libmp3lame (Join-Path $fixture.FullName 'track.mp3')
if ($LASTEXITCODE) { throw "MP3 fixture generation failed" }
$env:SYNTRAGRAM_TDJSON = $dll
$env:SYNTRAGRAM_FIXTURE_AUDIO = $fixture.FullName
$env:SYNTRAGRAM_SMOKE_AUDIO = '1'
$env:SYNTRAGRAM_FIXTURE_EXPECT_NETWORK = 'test'
$env:SYNTRAGRAM_TEST_API_ID = '43'
$env:SYNTRAGRAM_TEST_API_HASH = '00000000000000000000000000000000'
& .\target\debug\syntragram.exe --test-dc
```

Put the audio DLLs beside the executable before launch. Open Connect, enter the absolute synthetic fixture DLL path printed by `$dll` and run **Check runtime**, then choose **Start test session** and **Open live chats**. Open **Offline fixture studio**, save the synthetic voice note and track to new absolute paths, then choose **Play saved audio** for each. Use temporary mode to avoid opening any existing profile. This fixture has no Telegram network path. Leave `SDL_AUDIODRIVER` unset to test physical output, or set it to `dummy` for silent control checks. Close this PowerShell session after testing to discard the environment variables.


## Forum attachments

Run `SYNTRAGRAM_SMOKE_FORUM_MEDIA=1 sh tests/fixtures/release-smoke.sh` with FFmpeg and FFprobe installed. The offline fixture submits document, photo, and video requests in two synthetic topics. It checks closed topics, type-specific denial, stale confirmation, a changed MP4, mismatched delivery updates, topic switching, and review after reopening an interrupted send. It creates a synthetic MP4 locally and never connects to Telegram.

## Audio and voice-note sending

Run `SYNTRAGRAM_SMOKE_AUDIO_SEND=1 sh tests/fixtures/release-smoke.sh` on Linux with FFmpeg and FFprobe. The fixture generates silent MP3 and mono Ogg/Opus files, then uses the forum attachment smoke to verify both native TDLib request shapes, unchanged staged bytes, explicit recipient confirmation, per-type permission, closed topics, stale and canceled review, changed files, and encrypted recovery after an interrupted voice send. The fixture does not contact Telegram.

## Voice recording

Run `SYNTRAGRAM_SMOKE_RECORDING=1 sh tests/fixtures/release-smoke.sh` on Linux with FFmpeg, FFprobe, and libsndfile with Opus encoding support. The test build injects one second of silent PCM or a synthetic microphone-denied result. It checks the recording lifecycle, permission, cancel, loss of focus, Streamer and topic transitions, native Opus encoding and readback, explicit topic send, and interrupted-delivery review. The fixture opens neither a microphone nor a Telegram session.

For the Linux native window smoke, compile `mock_sdl_capture.c` as `libSDL2-2.0.so.0` in a temporary test directory and select it with `LD_LIBRARY_PATH` for the isolated fixture process only. Set `SDL_AUDIODRIVER=syntragram_fixture_disabled` so an accidentally selected real SDL backend cannot start a device. The shim exposes `syntragram_fixture_capture_identity` for checking which library is loaded before clicking Record. Keep the real libsndfile installed. Open **Design reviews** in a saved synthetic forum profile with the forum-media fixture enabled. Record, stop for review, and discard, then repeat and explicitly send with the synthetic caption `Recorded fixture`. The fixture checks the exact topic and Opus bytes. Never put the shim in a regular Syntragram install directory.

## QR authorization

On Linux with private tmpfs storage under `/dev/shm` and no active swap, run `SYNTRAGRAM_SMOKE_QR=1 unshare -Urn -- sh tests/fixtures/release-smoke.sh`. The synthetic TDLib library checks explicit QR requests, replacement, replay and invalid links, Streamer revocation, transition through two-step verification, cancellation and rejection on saved profiles. Unit tests drive the display expiry directly. The fixture never connects to Telegram.


## Remove a group member

Set `SYNTRAGRAM_FIXTURE_MEMBER_REMOVE=1` in a saved offline profile. In **Fixture volunteer group**, open **Details → Browse members**, use **Remove** on **Sable Field**, review, and then choose **Confirm removal**. The fixture records a single exact write and reports that Sable left. Review **Coral Dune** in the same group to simulate a denial and verify that this member is still present. Basic groups remain read-only for removal. The owner and administrator rows have no Remove action. Run with `SYNTRAGRAM_SMOKE_MEMBER_REMOVE=1` to exercise the worker path.


## Email verification

Run the isolated release fixture with `SYNTRAGRAM_SMOKE_EMAIL=1` to drive phone → email address → email code → phone code → two-step password. The synthetic TDLib sends a rejection and a late response so the test can check explicit retry, privacy invalidation, and session cleanup. It records request kinds only.


## Private folder creation

Set `SYNTRAGRAM_SMOKE_FOLDER_CREATE=1` for the isolated worker suite. It verifies the single included chat and all folder flags, existing folder order, a denial, duplicate prevention, Streamer cancellation, the original chat position and the saved draft.
