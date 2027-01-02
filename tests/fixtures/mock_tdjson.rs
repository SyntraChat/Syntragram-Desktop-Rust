//! Deterministic TDLib JSON ABI fixture for the native GUI smoke test. No networking.
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::{CStr, CString, c_char, c_int},
    fs,
    io::Write,
    path::PathBuf,
    sync::Mutex,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const CHAT: i64 = 6_800_123_300;
const DOCUMENT: &[u8] = b"Syntragram offline document fixture\n";
static REMOVED_MEMBER: Mutex<bool> = Mutex::new(false);
static CREATED_FOLDER: Mutex<Option<Value>> = Mutex::new(None);
static REACTIONS: Mutex<[bool; 2]> = Mutex::new([false, true]);
static PINNED_MESSAGE: Mutex<i64> = Mutex::new(10);
static STUDIO_PAGES: Mutex<u32> = Mutex::new(0);
static CACHE: Mutex<Option<PathBuf>> = Mutex::new(None);
static SESSION_DB: Mutex<Option<PathBuf>> = Mutex::new(None);
static HELD_DOWNLOAD: Mutex<Option<Value>> = Mutex::new(None);
static HELD_TEXT: Mutex<Option<Value>> = Mutex::new(None);
static HELD_SEARCH: Mutex<Option<Value>> = Mutex::new(None);
static MESSAGE_DATABASE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HELD_LOGOUT: Mutex<bool> = Mutex::new(false);
static PROFILE: Mutex<String> = Mutex::new(String::new());

static EVENTS: Mutex<VecDeque<CString>> = Mutex::new(VecDeque::new());
thread_local! { static LAST: RefCell<Option<CString>> = const { RefCell::new(None) }; }

fn event(mut value: Value) {
    value["@client_id"] = json!(1);
    EVENTS
        .lock()
        .unwrap()
        .push_back(CString::new(value.to_string()).unwrap());
}

fn fixture_chat() -> Value {
    json!({"@type":"chat","id":CHAT,"title":"Offline fixture studio","unread_count":2,
        "type":{"@type":"chatTypePrivate","user_id":58},
        "permissions":{"can_send_basic_messages":true,"can_send_documents":true,"can_send_photos":true,"can_send_videos":true},
        "positions":[{"list":{"@type":"chatListMain"},"order":"9200","is_pinned":false}],
        "is_marked_as_unread":false,"notification_settings":notifications(),
        "last_message":message(30,"A synthetic conversation from the offline fixture.",false)})
}

fn message(id: i64, text: &str, outgoing: bool) -> Value {
    let mut row = json!({"@type":"message","id":id,"chat_id":CHAT,"date":1706936400,"sender_id":{"@type":"messageSenderUser","user_id":58},
        "is_outgoing":outgoing,"content":{"@type":"messageText","text":{"@type":"formattedText","text":text,"entities":[]}}});
    row["can_be_saved"] = json!(true);
    if std::env::var_os("SYNTRAGRAM_FIXTURE_PINS").is_some() {
        if matches!(id, 10 | 46 | 47) {
            row["can_be_saved"] = json!(true);
            row["is_pinned"] = json!(id == *PINNED_MESSAGE.lock().unwrap() || id == 10);
        }
        if id == 10 {
            row["content"]["text"] = json!({"@type":"formattedText","text":"Fixture release agenda private words",
                "entities":[{"@type":"textEntity","offset":23,"length":13,"type":{"@type":"textEntityTypeSpoiler"}}]});
        }
    }
    if id == 47 && std::env::var_os("SYNTRAGRAM_FIXTURE_REACTIONS").is_some() {
        row["interaction_info"] = reaction_counts();
    }
    row
}

fn forwarding_group(offset: i64) -> Value {
    let status = match offset {
        510 | 514 => "chatMemberStatusLeft",
        511 | 513 => "chatMemberStatusRestricted",
        _ => "chatMemberStatusMember",
    };
    json!({"@type":"supergroup", "id":9000 + offset,
        "is_channel":offset == 510, "is_forum":offset == 515,
        "is_direct_messages_group":false, "is_broadcast_group":false,
        "paid_message_star_count":if offset == 518 { 5 } else { 0 },
        "status":{"@type":status,"is_member":offset != 510 && offset != 514}})
}

fn details_group(group: i64) -> Value {
    json!({"@type":"supergroup","id":group,"status":{"@type":"chatMemberStatusMember"},
        "is_channel":group == 9701,"is_broadcast_group":false,"is_direct_messages_group":false,
        "is_forum":false,"restriction_info":null,"member_count":if group == 9700 {51} else {0}})
}

fn details_member(user: i64, role: &str) -> Value {
    json!({"@type":"chatMember","member_id":{"@type":"messageSenderUser","user_id":user},
        "status":{"@type":role,"is_member":true}})
}

fn forward_fixture_content(message: i64) -> Option<Value> {
    Some(match message {
        47 => json!({"@type":"messageText","text":{"text":"Synthetic text forward"}}),
        200 | 211 => json!({"@type":"messagePhoto","is_secret":false,"has_spoiler":false,"photo":{"sizes":[]}}),
        201 => json!({"@type":"messageDocument","document":{"file_name":"synthetic.txt"}}),
        202 => json!({"@type":"messageVideo","has_spoiler":false,"is_secret":false,"video":{"duration":2,"width":96,"height":64}}),
        203 => json!({"@type":"messageAudio","audio":{"duration":2,"title":"Silent fixture"}}),
        204 => json!({"@type":"messageVoiceNote","voice_note":{"duration":2}}),
        205 => json!({"@type":"messageVideoNote","is_secret":false,"video_note":{"duration":2,"length":96}}),
        206 => json!({"@type":"messagePhoto","is_secret":false,"has_spoiler":true}),
        207 | 209 => json!({"@type":"messageDocument","document":{"file_name":"restricted.txt"}}),
        208 => json!({"@type":"messageVideoNote","is_secret":true,"video_note":{"duration":2,"length":96}}),
        210 => json!({"@type":"messagePhoto","has_spoiler":false,"is_secret":false,"caption":{"text":"Spoiler",
            "entities":[{"offset":0,"length":7,"type":{"@type":"textEntityTypeSpoiler"}}]}}),
        _ => return None,
    })
}

fn reaction_counts() -> Value {
    let selected = *REACTIONS.lock().unwrap();
    let reaction = |emoji, count, chosen| {
        json!({
            "@type":"messageReaction","type":{"@type":"reactionTypeEmoji","emoji":emoji},
            "is_chosen":chosen,"total_count":count,"recent_sender_ids":[]
        })
    };
    json!({"@type":"messageInteractionInfo","reactions":{"@type":"messageReactions","are_tags":false,
        "reactions":[reaction("👍",2 + u32::from(selected[0]),selected[0]),
                     reaction("❤️",1 + u32::from(selected[1]),selected[1])]}})
}

fn formatted_fixture() -> Value {
    let text = "🌙 Code sample
println!(\"Moon\");
Read the guide. Spoiler: violet lantern";
    let span = |token: &str, entity_type: Value| {
        let start = text.find(token).unwrap();
        json!({"offset":text[..start].encode_utf16().count(),"length":token.encode_utf16().count(),"type":entity_type})
    };
    let mut row = message(48, text, false);
    row["can_be_saved"] = json!(true);
    row["content"]["text"]["entities"] = json!([
        span("println!(\"Moon\");", json!({"@type":"textEntityTypeCode"})),
        span(
            "the guide",
            json!({"@type":"textEntityTypeTextUrl","url":"https://example.invalid/guide"})
        ),
        span("violet lantern", json!({"@type":"textEntityTypeSpoiler"}))
    ]);
    row
}

fn photo_fixture(size: usize, concealed: bool) -> Value {
    let mut row = message(if concealed { 51 } else { 52 }, "", false);
    let file_id = if concealed { 88 } else { 85 };
    let caption = if concealed {
        "An image spoiler fixture"
    } else {
        "Cloud garden · hidden sun"
    };
    let entities = if concealed {
        json!([])
    } else {
        json!([{"@type":"textEntity","offset":15,"length":10,"type":{"@type":"textEntityTypeSpoiler"}}])
    };
    let variant = |id, width, height, downloadable, variant_size| {
        json!({
            "@type":"photoSize", "type":"m", "width":width, "height":height, "progressive_sizes":[],
            "photo":{"@type":"file","id":id,"size":variant_size,"expected_size":variant_size,
                "local":{"@type":"localFile","can_be_downloaded":downloadable,"is_downloading_completed":false}}
        })
    };
    row["can_be_saved"] = json!(true);
    row["content"] = json!({"@type":"messagePhoto","is_secret":false,"has_spoiler":concealed,
    "show_caption_above_media":false,"video":null,
    "caption":{"@type":"formattedText","text":caption,"entities":entities},
    "photo":{"@type":"photo","sizes":[
        variant(86, 5000, 3000, true, size),
        variant(file_id, 720, 406, true, size),
        variant(87, 960, 540, false, size),
        variant(89, 96, 54, true, size)
    ]}});
    row
}

fn audio_fixture(id: i64, file_id: i64, size: usize, track: bool, savable: bool) -> Value {
    let mut row = message(id, "", false);
    row["can_be_saved"] = json!(savable);
    let data = json!({"@type":"file","id":file_id,"size":size,"local":{
        "can_be_downloaded":true,"is_downloading_completed":false
    }});
    row["content"] = if track {
        json!({"@type":"messageAudio","audio":{"@type":"audio","duration":65,
            "title":"Silent studio track","performer":"Offline fixture","mime_type":"audio/mpeg",
            "file_name":"track.mp3","audio":data},"caption":{"@type":"formattedText","text":"","entities":[]}})
    } else {
        let caption = if savable {
            "Synthetic voice note"
        } else {
            "Protected fixture voice"
        };
        json!({"@type":"messageVoiceNote","is_listened":false,"voice_note":{"@type":"voiceNote",
            "duration":if savable { 18 } else { 7 },"mime_type":"audio/ogg","voice":data},
            "caption":{"@type":"formattedText","text":caption,"entities":[]}})
    };
    row
}

fn video_fixture(id: i64, file_id: i64, note: bool, savable: bool, spoiler: bool) -> Option<Value> {
    let root = PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_VIDEO")?);
    let size = fs::metadata(root.join(if note { "note.mp4" } else { "video.mp4" })).ok()?.len();
    let mut row = message(id, "", false);
    row["can_be_saved"] = json!(savable);
    let file = json!({"@type":"file","id":file_id,"size":size,"local":{"can_be_downloaded":true}});
    row["content"] = if note {
        json!({"@type":"messageVideoNote","is_viewed":false,"is_secret":false,
            "video_note":{"duration":2,"length":96,"video":file}})
    } else {
        json!({"@type":"messageVideo","is_secret":false,"has_spoiler":spoiler,
            "video":{"duration":2,"width":160,"height":90,"file_name":"synthetic.mp4","video":file},
            "caption":{"@type":"formattedText","text":"Synthetic color video","entities":[]}})
    };
    Some(row)
}

fn file(id: i64, size: usize, path: &str, downloaded: usize, uploaded: usize) -> Value {
    json!({"@type":"file","id":id,"size":size,"expected_size":size,
        "local":{"path":path,"is_downloading_completed":downloaded == size,"downloaded_size":downloaded},
        "remote":{"uploaded_size":uploaded}})
}

fn document(mid: i64, file_id: i64, name: &str, size: usize, outgoing: bool) -> Value {
    let mut row = message(mid, "", outgoing);
    row["can_be_saved"] = json!(true);
    row["content"] = json!({"@type":"messageDocument","document":{"file_name":name,"document":file(file_id,size,"",0,0)}});
    row
}

fn notifications() -> Value {
    json!({"@type":"chatNotificationSettings","use_default_mute_for":true,"mute_for":0,
        "use_default_sound":false,"sound_id":"41","use_default_show_preview":true,"show_preview":true,
        "use_default_mute_stories":true,"mute_stories":false,"use_default_story_sound":true,"story_sound_id":"0",
        "use_default_show_story_poster":true,"show_story_poster":false,
        "use_default_disable_pinned_message_notifications":false,"disable_pinned_message_notifications":true,
        "use_default_disable_mention_notifications":true,"disable_mention_notifications":false})
}

fn email_code_challenge() {
    event(json!({"@type":"updateAuthorizationState","authorization_state":{
        "@type":"authorizationStateWaitEmailCode","allow_apple_id":true,"allow_google_id":true,
        "code_info":{"@type":"emailAddressAuthenticationCodeInfo",
            "email_address_pattern":"OFFLINE_EMAIL_PATTERN_MUST_NOT_DISPLAY","length":6}
    }}));
}

fn email_fixture_record(stage: &str) {
    let path = std::env::var_os("SYNTRAGRAM_FIXTURE_EMAIL").unwrap();
    let mut log = fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    writeln!(log, "{stage}").unwrap();
}

fn fixture_folders() -> Value {
    json!({"@type":"updateChatFolders","main_chat_list_position":1,"chat_folders":[
        {"@type":"chatFolderInfo","id":9,"name":{"@type":"chatFolderName","text":{"@type":"formattedText","text":"Studio","entities":[]}}},
        {"@type":"chatFolderInfo","id":7,"name":{"@type":"chatFolderName","text":{"@type":"formattedText","text":"Reading","entities":[]}}}
    ]})
}

fn auth(name: &str) {
    event(json!({"@type":"updateAuthorizationState","authorization_state":{"@type":name}}));
}

#[unsafe(no_mangle)]
pub extern "C" fn td_create_client_id() -> c_int {
    if let Some(marker) = std::env::var_os("SYNTRAGRAM_FIXTURE_CLIENT_MARKER") {
        fs::write(marker, b"synthetic client created").unwrap();
    }
    EVENTS.lock().unwrap().clear();
    *STUDIO_PAGES.lock().unwrap() = 0;
    *PINNED_MESSAGE.lock().unwrap() = 10;
    *REACTIONS.lock().unwrap() = [false, true];
    *HELD_DOWNLOAD.lock().unwrap() = None;
    auth("authorizationStateWaitTdlibParameters");
    1
}

fn synthetic_qr(token: &str) {
    event(json!({"@type":"updateAuthorizationState","authorization_state":{
        "@type":"authorizationStateWaitOtherDeviceConfirmation",
        "link":format!("tg://login?token={token}")
    }}));
}

static PUBLIC_MEMBER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn td_send(_: c_int, bytes: *const c_char) {
    let request: Value =
        serde_json::from_slice(unsafe { CStr::from_ptr(bytes) }.to_bytes()).unwrap();
    let mut reply = json!({"@type":"ok"});
    match request["@type"].as_str().unwrap_or("") {
        "checkChatInviteLink" if std::env::var_os("SYNTRAGRAM_FIXTURE_INVITE").is_some() => {
            let link = request["invite_link"].as_str().unwrap_or_default();
            let (title, approval, chat) = match link {
                "https://t.me/+Offline_Approval_Invite" => ("Synthetic Approval Group", true, 0),
                "https://t.me/+Offline_Direct_Invite" => ("Synthetic Direct Group", false, 0),
                "https://t.me/+Offline_Member_Invite" => ("Synthetic Known Group", false, -9002),
                "https://t.me/+Offline_Expired_Invite" => {
                    eprintln!("Offline fixture returned an expired invite.");
                    reply = json!({"@type":"error","code":400,"message":"INVITE_HASH_EXPIRED"});
                    reply["@extra"] = request["@extra"].clone();
                    event(reply);
                    return;
                }
                _ => panic!("Unsupported synthetic invite fixture"),
            };
            reply = json!({"@type":"chatInviteLinkInfo","chat_id":chat,"accessible_for":0,
                "title":title,"type":{"@type":"inviteLinkChatTypeSupergroup"},"member_count":17,
                "subscription_info":null,"creates_join_request":approval});
        }
        "joinChatByInviteLink" if std::env::var_os("SYNTRAGRAM_FIXTURE_INVITE").is_some() => {
            use std::sync::atomic::{AtomicBool,Ordering};
            static DIRECT: AtomicBool = AtomicBool::new(false);
            static APPROVAL: AtomicBool = AtomicBool::new(false);
            reply = match request["invite_link"].as_str().unwrap_or_default() {
                "https://t.me/+Offline_Direct_Invite" => {
                    assert!(!DIRECT.swap(true,Ordering::SeqCst));
                    json!({"@type":"chatJoinResultSuccess","chat_id":-9002})
                }
                "https://t.me/+Offline_Approval_Invite" => {
                    assert!(!APPROVAL.swap(true,Ordering::SeqCst));
                    json!({"@type":"chatJoinResultRequestSent"})
                }
                _ => panic!("Unexpected synthetic invite acceptance"),
            };
        }
        "getChat" if request["chat_id"] == -9002 => {
            reply = json!({"@type":"chat","id":-9002,
                "type":{"@type":"chatTypeSupergroup","supergroup_id":9002,"is_channel":false},
                "has_protected_content":true,"title":"Fixture protected membership"});
        }
        "getSupergroup" if request["supergroup_id"] == 9002 => {
            reply = json!({"@type":"supergroup","id":9002,"status":{"@type":"chatMemberStatusMember"}});
        }
        "openChat" | "viewMessages" | "getChatHistory" if request["chat_id"] == -9002 => {
            panic!("Invite review must never open or read the invite chat");
        }

        "joinChat" | "leaveChat" if request["chat_id"] == -8001
            && std::env::var_os("SYNTRAGRAM_FIXTURE_PUBLIC_MEMBERSHIP").is_some() =>
        {
            use std::sync::atomic::Ordering;
            let joining = request["@type"] == "joinChat";
            assert_ne!(PUBLIC_MEMBER.swap(joining, Ordering::SeqCst), joining);
            if joining {
                reply = json!({"@type":"chatJoinResultSuccess","chat_id":-8001});
            }
        }
        "openChat" | "joinChat" | "leaveChat" | "viewMessages" | "sendMessage" if request["chat_id"] == -8001 => {
            panic!("The public preview must not open, join, mark or write to the public chat.");
        }
        "getOption" => reply = json!({"@type":"optionValueString","value":"1.8.72"}),
        "setTdlibParameters" => {
            MESSAGE_DATABASE.store(request["use_message_database"].as_bool().unwrap(), std::sync::atomic::Ordering::Relaxed);
            assert_eq!(request["use_secret_chats"], false);
            let db = PathBuf::from(request["database_directory"].as_str().unwrap());
            let cache = PathBuf::from(request["files_directory"].as_str().unwrap());
            let alias = if db.file_name().and_then(|name| name.to_str()) == Some("tdlib") {
                db.parent()
                    .and_then(|p| p.file_name())
                    .and_then(|p| p.to_str())
                    .unwrap_or_default()
            } else {
                ""
            };
            if let Ok(expected) = std::env::var("SYNTRAGRAM_FIXTURE_EXPECT_NETWORK") {
                let test = expected == "test";
                let namespace = if test {
                    "syntragram-test-dc"
                } else {
                    "syntragram"
                };
                let id = if test { 43 } else { 17 };
                let cache_ok = cache
                    .parent()
                    .and_then(|path| path.file_name())
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(&format!("{namespace}-session-")));
                let database_ok = if alias.is_empty() {
                    cache.parent() == Some(db.as_path())
                        || (std::env::var_os("SYNTRAGRAM_FIXTURE_QR_REQUESTS").is_some()
                            && db.parent() == Some(std::path::Path::new("/dev/shm")))
                } else {
                    db.ancestors()
                        .nth(3)
                        .and_then(|path| path.file_name())
                        .and_then(|name| name.to_str())
                        == Some(namespace)
                };
                if request["use_test_dc"] != test
                    || request["api_id"] != id
                    || !cache_ok
                    || !database_ok
                {
                    let mut error = json!({"@type":"error","code":400,"message":"Unexpected fixture launch namespace"});
                    error["@extra"] = request["@extra"].clone();
                    event(error);
                    return;
                }
                eprintln!(
                    "Offline fixture verified {expected} mode, credential slot, and data paths."
                );
            }
            *PROFILE.lock().unwrap() = alias.to_owned();
            *CACHE.lock().unwrap() = Some(cache);
            let marker = db.join("fixture-session");
            if std::env::var_os("SYNTRAGRAM_FIXTURE_CHECK_LEGACY_KEY").is_some()
                && marker.is_file()
                && request["database_encryption_key"]
                    != "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
            {
                event(
                    json!({"@type":"error","@extra":request["@extra"],"code":400,"message":"Synthetic key refusal"}),
                );
                return;
            }
            *SESSION_DB.lock().unwrap() = Some(db.clone());
            let reopened = marker.is_file();
            fs::write(marker, b"synthetic session state").unwrap();
            if !alias.is_empty() {
                eprintln!(
                    "Offline fixture profile {alias}: {}",
                    if reopened { "reopened" } else { "created" }
                );
            }
            event(fixture_folders());
            event(
                json!({"@type":"updateOption","name":"my_id","value":{"@type":"optionValueInteger","value":"1001"}}),
            );
            if std::env::var_os("SYNTRAGRAM_FIXTURE_QR_REQUESTS").is_some()
                || std::env::var_os("SYNTRAGRAM_FIXTURE_EMAIL").is_some() {
                auth("authorizationStateWaitPhoneNumber");
            } else {
                auth("authorizationStateReady");
            }
            event(
                json!({"@type":"updateConnectionState","state":{"@type":"connectionStateReady"}}),
            );
        }
        "setAuthenticationPhoneNumber" if std::env::var_os("SYNTRAGRAM_FIXTURE_EMAIL").is_some() => {
            assert_eq!(request["phone_number"], "+1000");
            auth("authorizationStateWaitEmailAddress");
        }
        "setAuthenticationEmailAddress" => {
            assert_eq!(request["email_address"], "fixture@example.invalid");
            email_fixture_record("address");
            event(json!({"@type":"ok","@extra":request["@extra"]}));
            if std::env::var_os("SYNTRAGRAM_FIXTURE_HOLD_EMAIL").is_none() {
                email_code_challenge();
            }
            return;
        }
        "checkAuthenticationEmailCode" => {
            assert_eq!(request["code"]["@type"], "emailAddressAuthenticationCode");
            email_fixture_record("code");
            match request["code"]["code"].as_str() {
                Some("000000") => reply = json!({"@type":"error","code":400,
                    "message":"OFFLINE_EMAIL_ERROR_MUST_NOT_DISPLAY"}),
                Some("000111") => auth("authorizationStateWaitCode"),
                _ => panic!("Unexpected synthetic email code routing"),
            }
        }
        "checkAuthenticationCode" if std::env::var_os("SYNTRAGRAM_FIXTURE_EMAIL").is_some() => {
            assert_eq!(request["code"], "00222");
            email_fixture_record("phone-code");
            auth("authorizationStateWaitPassword");
        }
        "checkAuthenticationPassword" if std::env::var_os("SYNTRAGRAM_FIXTURE_EMAIL").is_some() => {
            assert_eq!(request["password"], "offline fixture password");
            email_fixture_record("password");
            auth("authorizationStateReady");
        }
        "requestQrCodeAuthentication" => {
            assert_eq!(request["other_user_ids"], json!([]));
            let path = std::env::var_os("SYNTRAGRAM_FIXTURE_QR_REQUESTS").expect("unexpected QR request");
            let mut log = fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
            writeln!(log, "requested").unwrap();
            assert!(PROFILE.lock().unwrap().is_empty());
            assert_eq!(
                SESSION_DB.lock().unwrap().as_ref().unwrap().parent(),
                Some(std::path::Path::new("/dev/shm"))
            );
            event(json!({"@type":"ok","@extra":request["@extra"]}));
            synthetic_qr("OFFLINE_FIXTURE_ONE_NOT_A_CREDENTIAL");
            return;
        }
        "checkAuthenticationPassword" if std::env::var_os("SYNTRAGRAM_FIXTURE_QR_REQUESTS").is_some() => {
            assert_eq!(request["password"], "synthetic fixture password");
            auth("authorizationStateReady");
        }
        "getMe" => {
            let id = std::env::var_os("SYNTRAGRAM_FIXTURE_ACCOUNT")
                .and_then(|path| fs::read_to_string(path).ok())
                .and_then(|value| value.trim().parse::<i64>().ok())
                .unwrap_or(1001);
            reply = json!({"@type":"user","id":id});
        }
        "getChatMember" if std::env::var_os("SYNTRAGRAM_FIXTURE_MEMBER_REMOVE").is_some()
            && request["chat_id"] == CHAT + 630
            && matches!(request["member_id"]["user_id"].as_i64(), Some(72 | 73 | 1001)) =>
        {
            let user = request["member_id"]["user_id"].as_i64().unwrap();
            assert_eq!(request["member_id"]["@type"], "messageSenderUser");
            reply = match user {
                1001 => {
                    let mut member = details_member(user, "chatMemberStatusAdministrator");
                    member["status"]["rights"]["can_restrict_members"] = json!(true);
                    member
                }
                72 if *REMOVED_MEMBER.lock().unwrap() => details_member(user, "chatMemberStatusLeft"),
                72 | 73 => details_member(user, "chatMemberStatusMember"),
                _ => unreachable!(),
            };
        }
        "setChatMemberStatus" => {
            assert!(std::env::var_os("SYNTRAGRAM_FIXTURE_MEMBER_REMOVE").is_some());
            assert_eq!(request["chat_id"], CHAT + 630);
            assert_eq!(request["member_id"]["@type"], "messageSenderUser");
            assert_eq!(request["status"], json!({"@type":"chatMemberStatusLeft"}));
            if request["member_id"]["user_id"] == 72 {
                let mut removed = REMOVED_MEMBER.lock().unwrap();
                assert!(!*removed, "duplicate member-removal request");
                *removed = true;
                reply = json!({"@type":"ok"});
                eprintln!("Offline fixture applied exactly one reviewed member removal.");
            } else {
                assert_eq!(request["member_id"]["user_id"], 73);
                reply = json!({"@type":"error","code":403,"message":"CHAT_ADMIN_REQUIRED"});
                eprintln!("Offline fixture denied the second supergroup member removal.");
            }
        }
        "getChatMember" if matches!(request["chat_id"].as_i64(), Some(chat) if matches!(chat - CHAT, 630 | 631)) => {
            let user = request["member_id"]["user_id"].as_i64().unwrap();
            assert_eq!(request["member_id"]["@type"], "messageSenderUser");
            assert!(matches!(user, 701 | 702 | 704));
            reply = details_member(user, if user == 701 { "chatMemberStatusMember" } else { "chatMemberStatusLeft" });
        }
        "addChatMembers" => {
            assert!(std::env::var_os("SYNTRAGRAM_FIXTURE_MEMBER_ADD").is_some());
            assert_eq!(request["chat_id"], CHAT + 630);
            assert_eq!(request["user_ids"], json!([702,704]));
            reply = json!({"@type":"failedToAddMembers","failed_to_add_members":[
                {"@type":"failedToAddMember","user_id":704,"premium_would_allow_invite":false,
                 "premium_required_to_send_messages":false}]});
            eprintln!("Offline fixture acknowledged exactly the reviewed eligible supergroup contacts.");
        }
        "addChatMember" => {
            assert!(std::env::var_os("SYNTRAGRAM_FIXTURE_MEMBER_ADD").is_some());
            assert_eq!(request["chat_id"], CHAT + 631);
            assert_eq!(request["user_id"], 702);
            assert_eq!(request["forward_limit"], 0);
            reply = json!({"@type":"error","code":403,"message":"CHAT_ADMIN_REQUIRED"});
            eprintln!("Offline fixture denied the basic-group addition.");
        }
        "createNewBasicGroupChat" => {
            assert!(std::env::var_os("SYNTRAGRAM_FIXTURE_GROUP_CREATE").is_some());
            assert_eq!(request["user_ids"], json!([701,702]));
            assert_eq!(request["message_auto_delete_time"], 0);
            let title = request["title"].as_str().unwrap();
            let (group, missing) = match title {
                "Complete fixture group" => (101, Vec::new()),
                "Partial fixture group" => (102, vec![json!({"@type":"failedToAddMember","user_id":702,
                    "premium_would_allow_invite":false,"premium_required_to_send_messages":false})]),
                _ => panic!("Unexpected explicit group creation"),
            };
            event(json!({"@type":"updateNewChat","chat":{"@type":"chat","id":-group,
                "title":title,"type":{"@type":"chatTypeBasicGroup","basic_group_id":group},
                "has_protected_content":false,"positions":[{"list":{"@type":"chatListMain"},"order":9201}]}}));
            reply = json!({"@type":"createdBasicGroupChat","chat_id":-group,
                "failed_to_add_members":{"@type":"failedToAddMembers","failed_to_add_members":missing}});
            eprintln!("Offline fixture acknowledged a reviewed group creation.");
        }
        "searchContacts" => {
            assert_eq!(request["limit"], 8);
            reply = match request["query"].as_str() {
                Some("throttle") => {
                    json!({"@type":"error","code":429,"message":"Synthetic contact limit"})
                }
                Some("Add fixture") => json!({"@type":"users","total_count":3,"user_ids":[701,702,704]}),
                Some("Aster" | "aster") => {
                    json!({"@type":"users","total_count":1,"user_ids":[701]})
                }
                Some("") => json!({"@type":"users","total_count":4,"user_ids":[1001,701,702,703]}),
                _ => json!({"@type":"users","total_count":0,"user_ids":[]}),
            };
        }
        "getUser" if matches!(request["user_id"].as_i64(), Some(701..=704)) => {
            let user = request["user_id"].as_i64().unwrap();
            let (first, last) = match user {
                701 => ("Aster", "Orbit"),
                702 => ("Echo", "Harbor"),
                704 => ("Rowan", "Grove"),
                _ => ("Unavailable", "Fixture"),
            };
            reply = json!({"@type":"user","id":user,"first_name":first,"last_name":last,
                "is_contact":true,"have_access":user != 703,"type":{"@type":"userTypeRegular"}});
        }
        "createPrivateChat" => {
            assert_eq!(request["force"], false);
            reply = if request["user_id"] == 701 {
                eprintln!("Offline fixture opened the selected contact 701.");
                json!({"@type":"chat","id":701,"title":"Aster Orbit","type":{"@type":"chatTypePrivate","user_id":701},
                    "permissions":{"can_send_basic_messages":true},"positions":[]})
            } else {
                assert_eq!(request["user_id"], 702);
                json!({"@type":"error","code":403,"message":"Synthetic contact chat refusal"})
            };
        }
        "getSupergroup" if request["supergroup_id"] == 9730 => {
            reply = details_group(9730);
            reply["status"] = json!({"@type":"chatMemberStatusAdministrator","rights":{
                "can_invite_users":true,"can_post_messages":false,"can_restrict_members":true}});
            reply["member_count"] = json!(52);
        }
        "getBasicGroup" if request["basic_group_id"] == 9731 => {
            reply = json!({"@type":"basicGroup","id":9731,"member_count":8,"is_active":true,
                "status":{"@type":"chatMemberStatusCreator","is_member":true}});
        }
        "getSupergroup" if matches!(request["supergroup_id"].as_i64(), Some(9700 | 9701)) => {
            reply = details_group(request["supergroup_id"].as_i64().unwrap());
        }
        "getSupergroupFullInfo" => {
            let group = request["supergroup_id"].as_i64().unwrap();
            assert!(matches!(group, 9700 | 9701 | 9730));
            reply = json!({"@type":"supergroupFullInfo","member_count":if group == 9700 {51} else {0},
                "can_get_members":group != 9701,"has_hidden_members":group == 9701});
        }
        "getSupergroupMembers" if request["supergroup_id"] == 9730 => {
            assert!(std::env::var_os("SYNTRAGRAM_FIXTURE_MEMBER_REMOVE").is_some());
            assert_eq!(request["offset"], 0);
            assert_eq!(request["filter"]["@type"], "supergroupMembersFilterRecent");
            assert_eq!(request["limit"], 25);
            let mut members = vec![details_member(71,"chatMemberStatusCreator"),
                details_member(74,"chatMemberStatusAdministrator"),
                details_member(73,"chatMemberStatusMember"),
                details_member(1001,"chatMemberStatusAdministrator")];
            if !*REMOVED_MEMBER.lock().unwrap() {
                members.insert(1, details_member(72,"chatMemberStatusMember"));
            }
            reply = json!({"@type":"chatMembers","total_count":members.len(),"members":members});
        }
        "getSupergroupMembers" => {
            assert_eq!(request["supergroup_id"], 9700);
            assert_eq!(request["filter"]["@type"], "supergroupMembersFilterRecent");
            assert_eq!(request["limit"], 25);
            let rows = match request["offset"].as_i64().unwrap() {
                0 => vec![details_member(71,"chatMemberStatusCreator"),
                    details_member(72,"chatMemberStatusMember"),details_member(79,"chatMemberStatusLeft")],
                3 => vec![details_member(72,"chatMemberStatusMember"),details_member(73,"chatMemberStatusMember")],
                5 => Vec::new(),
                _ => panic!("Unexpected roster offset"),
            };
            reply = json!({"@type":"chatMembers","total_count":999,"members":rows});
            eprintln!("Offline fixture served a verified roster page.");
        }
        "getBasicGroup" => {
            assert_eq!(request["basic_group_id"], 9702);
            reply = json!({"@type":"basicGroup","id":9702,"member_count":2,"is_active":true,
                "status":{"@type":"chatMemberStatusRestricted","is_member":true,
                "permissions":{"can_send_basic_messages":false}}});
        }
        "getBasicGroupFullInfo" if request["basic_group_id"] == 9731 => {
            assert!(std::env::var_os("SYNTRAGRAM_FIXTURE_MEMBER_REMOVE").is_some());
            reply = json!({"@type":"basicGroupFullInfo",
                "members":[details_member(1001,"chatMemberStatusCreator"),
                           details_member(72,"chatMemberStatusMember")]});
        }
        "getBasicGroupFullInfo" => {
            assert_eq!(request["basic_group_id"], 9702);
            reply = json!({"@type":"basicGroupFullInfo",
                "members":[details_member(71,"chatMemberStatusCreator"),
                           details_member(73,"chatMemberStatusMember")]});
        }
        "getSupergroup" if request["supergroup_id"] == 9101 => {
            reply = json!({"@type":"supergroup","id":9101,"is_forum":true,"is_channel":false,
                "is_broadcast_group":false,"is_direct_messages_group":false,
                "status":{"@type":"chatMemberStatusMember"},"paid_message_star_count":0});
        }
        "getSupergroup" if matches!(request["supergroup_id"].as_i64(), Some(9510..=9518)) => {
            reply = forwarding_group(request["supergroup_id"].as_i64().unwrap() - 9000);
        }
        "getForumTopics" => {
            assert_eq!(request["chat_id"], CHAT + 500);
            let media = std::env::var_os("SYNTRAGRAM_FIXTURE_FORUM_MEDIA").is_some();
            let topics = if request["offset_forum_topic_id"] == 0 {
                let mut topics = vec![
                    json!({"info":{"chat_id":CHAT+500,"forum_topic_id":1,"name":"General","is_general":true,"is_hidden":false,"is_closed":false}}),
                    json!({"info":{"chat_id":CHAT+500,"forum_topic_id":10,"name":"Design reviews","is_general":false,"is_hidden":false,"is_closed":!media}}),
                ];
                if media {
                    topics.push(json!({"info":{"chat_id":CHAT+500,"forum_topic_id":20,"name":"Closed fixture topic","is_general":false,"is_hidden":false,"is_closed":true}}));
                }
                topics
            } else {
                Vec::new()
            };
            reply = json!({"@type":"forumTopics","topics":topics,"next_offset_date":0,
                "next_offset_message_id":0,"next_offset_forum_topic_id":0});
        }
        "searchChatMessages" => {
            assert!(std::env::var_os("SYNTRAGRAM_FIXTURE_MESSAGE_SEARCH").is_some());
            assert!(MESSAGE_DATABASE.load(std::sync::atomic::Ordering::Relaxed));
            assert_eq!(request["chat_id"], CHAT);
            assert_eq!(request["topic_id"], Value::Null);
            assert_eq!(request["sender_id"], Value::Null);
            assert_eq!(request["filter"], Value::Null);
            assert_eq!(request["limit"], 32);
            assert_eq!(request["offset"], 0);
            reply = match (request["query"].as_str().unwrap(), request["from_message_id"].as_i64().unwrap()) {
                ("Archive beacon", 0) => {
                    let mut protected = message(8, "Archive beacon protected fixture", false);
                    protected["can_be_saved"] = json!(false);
                    json!({"@type":"foundChatMessages","total_count":4,"next_from_message_id":7,
                        "messages":[protected,message(7,"Archive beacon first result",false)]})
                }
                ("Archive beacon", 7) => {
                    json!({"@type":"foundChatMessages","total_count":4,"next_from_message_id":0,
                        "messages":[message(7,"Archive beacon first result",false),
                                    message(5,"Archive beacon older result",false)]})
                }
                ("Hold fixture", 0) => {
                    let packet = json!({"@type":"foundChatMessages","@extra":request["@extra"],
                        "total_count":1,"next_from_message_id":0,
                        "messages":[message(4,"Hold fixture stale result",false)]});
                    *HELD_SEARCH.lock().unwrap() = Some(packet);
                    return;
                }
                ("Denied fixture", 0) => json!({"@type":"error","code":403,"message":"CHAT_FORBIDDEN"}),
                _ => panic!("Unexpected synthetic in-chat search request"),
            };
            eprintln!("Offline fixture returned a message search page.");
        }
        "getForumTopicHistory" => {
            assert_eq!(request["chat_id"], CHAT + 500);
            let topic = request["forum_topic_id"].as_i64().unwrap();
            let media = std::env::var_os("SYNTRAGRAM_FIXTURE_FORUM_MEDIA").is_some();
            assert!(matches!(topic, 1 | 10) || (media && topic == 20));
            if media {
                event(json!({"@type":"updateChatPermissions","chat_id":CHAT+500,"permissions":{
                    "can_send_basic_messages":true,"can_send_documents":true,"can_send_photos":topic != 10,"can_send_videos":true,
                    "can_send_audios":topic == 1,"can_send_voice_notes":topic == 10
                }}));
            }
            let mut row = message(
                110 + topic,
                if topic == 1 {
                    "General forum fixture"
                } else {
                    "Synthetic design conversation"
                },
                false,
            );
            row["chat_id"] = json!(CHAT + 500);
            row["topic_id"] = json!({"@type":"messageTopicForum","forum_topic_id":topic});
            let mut messages = vec![row];
            if topic == 1 && let Some(mut note) = video_fixture(112, 102, true, true, false) {
                note["chat_id"] = json!(CHAT + 500);
                note["topic_id"] = json!({"@type":"messageTopicForum","forum_topic_id":topic});
                messages.insert(0, note);
            }
            reply = json!({"@type":"messages","messages":messages});
        }
        "getChatHistory" if request["chat_id"] == 701 => {
            reply = json!({"@type":"messages","total_count":0,"messages":[]});
        }
        "getScopeNotificationSettings" => {
            reply = json!({"@type":"scopeNotificationSettings","mute_for":0,"show_preview":true});
        }
        "searchPublicChats" if std::env::var_os("SYNTRAGRAM_FIXTURE_PUBLIC_DIRECTORY").is_some() => {
            assert_eq!(request["query"], "Synthetic observatory");
            assert!(request["type_filter"].is_null());
            reply = json!({"@type":"chats","total_count":3,"chat_ids":[-8002,-8001,-8001]});
        }
        "getChat" if matches!(request["chat_id"].as_i64(), Some(-8001 | -8002)) => {
            let chat = request["chat_id"].as_i64().unwrap();
            reply = json!({"@type":"chat","id":chat,
                "title":if chat == -8001 {"Synthetic Observatory"} else {"Protected fixture result"},
                "type":{"@type":"chatTypeSupergroup","supergroup_id":-chat,"is_channel":true},
                "has_protected_content":chat == -8002,"view_as_topics":false});
        }
        "searchPublicChat" if std::env::var_os("SYNTRAGRAM_FIXTURE_PUBLIC_LOOKUP").is_some() => {
            assert_eq!(request["username"], "fixture_observatory");
            reply = json!({"@type":"chat","id":-8001,"title":"Synthetic Observatory",
                "type":{"@type":"chatTypeSupergroup","supergroup_id":8001,"is_channel":true},
                "has_protected_content":false,"view_as_topics":false});
        }
        "getSupergroup" if request["supergroup_id"] == 8001 => {
            let member = PUBLIC_MEMBER.load(std::sync::atomic::Ordering::SeqCst);
            reply = json!({"@type":"supergroup","id":8001,"is_channel":true,"is_forum":false,
                "is_broadcast_group":false,"is_direct_messages_group":false,"restriction_info":null,
                "status":{"@type":if member {"chatMemberStatusMember"} else {"chatMemberStatusLeft"}},
                "join_by_request":false,"member_count":42,
                "usernames":{"active_usernames":["Fixture_Observatory"]}});
        }
        "getChatHistory" if request["chat_id"] == -8001 => {
            assert_eq!(request["from_message_id"], 0);
            assert_eq!(request["offset"], 0);
            assert_eq!(request["limit"], 20);
            assert_eq!(request["only_local"], false);
            let mut visible = message(120, "Synthetic public preview text", false);
            visible["chat_id"] = json!(-8001);
            visible["can_be_saved"] = json!(true);
            let mut protected = message(119, "Protected fixture text", false);
            protected["chat_id"] = json!(-8001);
            protected["can_be_saved"] = json!(false);
            let mut unrelated = message(118, "Unrelated fixture text", false);
            unrelated["can_be_saved"] = json!(true);
            reply = json!({"@type":"messages","messages":[visible,protected,unrelated]});
        }
        "searchChatsOnServer" => {
            if std::env::var_os("SYNTRAGRAM_FIXTURE_ACCOUNT_SEARCH").is_some()
                && request["query"] == "Lighthouse"
                && request["limit"] == 8
                && request["type_filter"].is_null()
            {
                reply = json!({"@type":"chats","total_count":1,"chat_ids":[CHAT+200]});
                eprintln!("Offline fixture returned an account search result.");
            } else {
                reply = json!({"@type":"error","code":429,"message":"Synthetic search throttle"});
                eprintln!("Offline fixture declined the account search.");
            }
        }
        "createChatFolder" => {
            assert!(std::env::var_os("SYNTRAGRAM_FIXTURE_FOLDER_CREATE").is_some());
            let folder = &request["folder"];
            let title = folder["name"]["text"]["text"].as_str().unwrap();
            assert!(matches!(title, "Fixture box" | "Denied box"));
            assert_eq!(folder, &json!({"@type":"chatFolder",
                "name":{"@type":"chatFolderName","text":{"@type":"formattedText","text":title,"entities":[]},"animate_custom_emoji":false},
                "icon":null,"color_id":-1,"is_shareable":false,"pinned_chat_ids":[],
                "included_chat_ids":[CHAT],"excluded_chat_ids":[],
                "exclude_muted":false,"exclude_read":false,"exclude_archived":false,
                "include_contacts":false,"include_non_contacts":false,
                "include_bots":false,"include_groups":false,"include_channels":false}));
            if title == "Denied box" {
                reply = json!({"@type":"error","code":400,"message":"Synthetic folder limit"});
                eprintln!("Offline fixture denied one reviewed folder creation.");
            } else {
                let mut created = CREATED_FOLDER.lock().unwrap();
                assert!(created.is_none(), "duplicate folder creation");
                *created = Some(folder.clone());
                reply = json!({"@type":"chatFolderInfo","id":18,"name":folder["name"],
                    "icon":{"@type":"chatFolderIcon","name":"Custom"},"color_id":-1,
                    "is_shareable":false,"has_my_invite_links":false});
                let mut update = fixture_folders();
                update["chat_folders"].as_array_mut().unwrap().push(reply.clone());
                event(update);
                eprintln!("Offline fixture accepted exactly one reviewed private folder.");
            }
        }
        "getChatFolder" => {
            assert_eq!(request["chat_folder_id"], 18);
            reply = CREATED_FOLDER.lock().unwrap().clone().unwrap();
            reply.as_object_mut().unwrap().remove("icon");
        }
        "editChatFolder" | "addChatToList" if std::env::var_os("SYNTRAGRAM_FIXTURE_FOLDER_CREATE").is_some() => {
            panic!("Creating a folder must not edit existing folders or move the chat");
        }
        "getChat" if request["chat_id"] == CHAT && std::env::var_os("SYNTRAGRAM_FIXTURE_FOLDER_CREATE").is_some() => {
            reply = fixture_chat();
            reply["has_protected_content"] = json!(false);
        }
        "getChat" if request["chat_id"] == CHAT => reply = fixture_chat(),
        "getChat" if request["chat_id"] == CHAT + 200 => {
            reply = json!({"@type":"chat","id":CHAT+200,"title":"Remote lighthouse",
                "type":{"@type":"chatTypePrivate","user_id":59},
                "permissions":{"can_send_basic_messages":true},
                "positions":[{"list":{"@type":"chatListArchive"},"order":"35","is_pinned":false}]});
        }
        "loadChats" => {
            if request["chat_list"]["@type"] == "chatListMain" {
                event(
                    json!({"@type":"updateUser","user":{"id":58,"first_name":"Mira","last_name":"Fixture"}}),
                );
                event(json!({"@type":"updateNewChat","chat":fixture_chat()}));
                if std::env::var_os("SYNTRAGRAM_FIXTURE_LIST_MARKER").is_some() {
                    event(json!({"@type":"updateNewChat","chat":{
                        "id":CHAT+640,"title":"Fixture follow-up","unread_count":3,
                        "type":{"@type":"chatTypePrivate","user_id":640},
                        "positions":[{"list":{"@type":"chatListMain"},"order":"10"}]
                    }}));
                }
                if std::env::var_os("SYNTRAGRAM_FIXTURE_FORUM").is_some() {
                    event(
                        json!({"@type":"updateNewChat","chat":{"id":CHAT+500,"title":"Community Workshop",
                        "type":{"@type":"chatTypeSupergroup","supergroup_id":9101,"is_channel":false},
                        "view_as_topics":false,"permissions":{"can_send_basic_messages":true},
                        "positions":[{"list":{"@type":"chatListMain"},"order":"9199"}]}}),
                    );
                }
                if std::env::var_os("SYNTRAGRAM_FIXTURE_FORWARD").is_some() {
                    for (offset, title, writable) in [
                        (90, "Forward test inbox", true),
                        (91, "Rejected fixture inbox", true),
                        (92, "Read-only fixture", false),
                        (93, "Text-only fixture", true),
                        (94, "Topic-enabled fixture bot", true),
                        (95, "Paid fixture inbox", true),
                    ] {
                        let media = writable && offset != 93;
                        let user = if offset == 94 { "userTypeBot" } else { "userTypeRegular" };
                        event(json!({"@type":"updateUser","user":{"id":100+offset,
                            "type":{"@type":user,"has_topics":offset == 94},"have_access":true,
                            "paid_message_star_count":if offset == 95 {5} else {0}}}));
                        event(json!({"@type":"updateNewChat","chat":{
                            "id":CHAT + offset,"title":title,"type":{"@type":"chatTypePrivate","user_id":100 + offset},
                            "permissions":{"can_send_basic_messages":writable,
                                "can_send_photos":media,"can_send_documents":media,"can_send_videos":media,
                                "can_send_audios":media,"can_send_voice_notes":media,"can_send_video_notes":media},
                            "positions":[{"list":{"@type":"chatListMain"},"order":8000-offset}]
                        }}));
                    }
                }
                if std::env::var_os("SYNTRAGRAM_FIXTURE_MEMBER_REMOVE").is_some() {
                    for (user, name) in [(71,"Juniper Atlas"),(72,"Sable Field"),(73,"Coral Dune"),(74,"Wren Summit"),(1001,"Fixture Operator")] {
                        event(json!({"@type":"updateUser","user":{"@type":"user","id":user,"have_access":true,
                            "first_name":name,"last_name":"","type":{"@type":"userTypeRegular"},"have_access":true}}));
                    }
                }
                if std::env::var_os("SYNTRAGRAM_FIXTURE_MEMBER_ADD").is_some()
                    || std::env::var_os("SYNTRAGRAM_FIXTURE_MEMBER_REMOVE").is_some() {
                    for (offset, title) in [(630,"Fixture volunteer group"), (631,"Fixture local circle")] {
                        let chat_type = if offset == 630 {
                            json!({"@type":"chatTypeSupergroup","supergroup_id":9730,"is_channel":false})
                        } else {
                            json!({"@type":"chatTypeBasicGroup","basic_group_id":9731})
                        };
                        event(json!({"@type":"updateNewChat","chat":{
                            "id":CHAT+offset,"title":title,"type":chat_type,
                            "has_protected_content":false,"view_as_topics":false,
                            "notification_settings":notifications(),
                            "permissions":{"can_send_basic_messages":true},
                            "positions":[{"list":{"@type":"chatListMain"},"order":9230-offset+630}]
                        }}));
                    }
                }
                if std::env::var_os("SYNTRAGRAM_FIXTURE_CHAT_DETAILS").is_some() {
                    for (user, name) in [(71,"Juniper Atlas"),(72,"Sable Field"),(73,"Coral Dune")] {
                        event(json!({"@type":"updateUser","user":{"@type":"user","id":user,
                            "first_name":name,"last_name":"","type":{"@type":"userTypeRegular"},"have_access":true}}));
                    }
                    for (offset, title) in [(600,"Fixture neighborhood"),(601,"Fixture dispatch channel"),(602,"Fixture book club")] {
                        let chat_type = if offset == 602 {
                            json!({"@type":"chatTypeBasicGroup","basic_group_id":9702})
                        } else {
                            json!({"@type":"chatTypeSupergroup","supergroup_id":9700+offset-600,
                                "is_channel":offset==601})
                        };
                        event(json!({"@type":"updateNewChat","chat":{
                            "id":CHAT+offset,"title":title,"type":chat_type,
                            "has_protected_content":false,"view_as_topics":false,
                            "notification_settings":notifications(),
                            "permissions":{"can_send_basic_messages":offset==600},
                            "positions":[{"list":{"@type":"chatListMain"},"order":9210-offset+600}]
                        }}));
                    }
                }
                if std::env::var_os("SYNTRAGRAM_FIXTURE_MEDIA_FORWARD").is_some() {
                    for (offset, title) in [
                        (510, "Read-only fixture channel"),
                        (511, "Read-only fixture supergroup"),
                        (512, "Writable fixture supergroup"),
                        (513, "Restricted fixture supergroup"),
                        (514, "Former membership supergroup"),
                        (515, "Fixture forum"),
                        (516, "Writable fixture basic group"),
                        (517, "Text-only fixture supergroup"),
                        (518, "Paid fixture supergroup"),
                    ] {
                        let chat_type = if offset == 516 {
                            json!({"@type":"chatTypeBasicGroup","basic_group_id":9600})
                        } else {
                            event(json!({"@type":"updateSupergroup","supergroup":forwarding_group(offset)}));
                            json!({"@type":"chatTypeSupergroup","supergroup_id":9000+offset,
                                "is_channel":offset==510})
                        };
                        let writable = !matches!(offset, 510 | 511);
                        event(json!({"@type":"updateNewChat","chat":{
                            "id":CHAT+offset, "title":title, "type":chat_type,
                            "has_protected_content":false, "view_as_topics":false,
                            "permissions":{"can_send_basic_messages":writable,
                                "can_send_photos":writable && offset != 517},
                            "positions":[{"list":{"@type":"chatListMain"},"order":8200-offset}]
                        }}));
                    }
                }
                if std::env::var_os("SYNTRAGRAM_FIXTURE_LARGE_CATALOG").is_some() {
                    for index in 1..=525 {
                        let title = if index == 525 {
                            "Rare catalog beacon".to_owned()
                        } else {
                            format!("Fixture chat {index:03}")
                        };
                        event(json!({"@type":"updateNewChat","chat":{
                            "id": CHAT + 100 + index, "title": title,
                            "type":{"@type":"chatTypePrivate","user_id":100 + index},
                            "positions":[{"list":{"@type":"chatListMain"},"order":9100 - index,"is_pinned":false}]
                        }}));
                    }
                }
            } else if request["chat_list"]["@type"] == "chatListFolder"
                && request["chat_list"]["chat_folder_id"] == 9
            {
                let mut pages = STUDIO_PAGES.lock().unwrap();
                match *pages {
                    0 | 1 => {
                        let (offset, title, order) = if *pages == 0 {
                            (1, "Design review", "9200")
                        } else {
                            (2, "Release notes", "9100")
                        };
                        event(json!({"@type":"updateNewChat","chat":{
                            "id":CHAT + offset,"title":title,"type":{"@type":"chatTypePrivate","user_id":59 + offset},
                            "positions":[{"list":{"@type":"chatListFolder","chat_folder_id":9},"order":order,"is_pinned":false}]
                        }}));
                    }
                    _ => {
                        reply = json!({"@type":"error","code":404,"message":"fixture folder done"})
                    }
                }
                *pages += 1;
            } else {
                reply = json!({"@type":"error","code":404,"message":"fixture list done"});
            }
        }
        "toggleChatIsMarkedAsUnread" => {
            let chat = request["chat_id"].as_i64().unwrap();
            let marked = request["is_marked_as_unread"].as_bool().unwrap();
            if chat != CHAT {
                assert_eq!(chat, CHAT+640);
                assert!(std::env::var_os("SYNTRAGRAM_FIXTURE_LIST_MARKER").is_some());
                event(json!({"@type":"ok","@extra":request["@extra"]}));
                eprintln!("Offline fixture received list unread marker: {marked}.");
            }
            event(json!({"@type":"updateChatIsMarkedAsUnread","chat_id":chat,"is_marked_as_unread":marked}));
            if chat != CHAT { return; }
        }
        "setChatNotificationSettings" => {
            let settings = &request["notification_settings"];
            if settings["sound_id"] != "41"
                || settings["disable_pinned_message_notifications"] != true
            {
                reply = json!({"@type":"error","code":400,"message":"fixture metadata lost"});
            } else {
                event(
                    json!({"@type":"updateChatNotificationSettings","chat_id":request["chat_id"],"notification_settings":settings}),
                );
            }
        }
        "getChatHistory" if request["chat_id"].as_i64().is_some_and(|chat| (600..=602).contains(&(chat - CHAT)) || (630..=631).contains(&(chat - CHAT))) => {
            let mut row = message(27, "Synthetic group conversation", false);
            row["chat_id"] = request["chat_id"].clone();
            reply = json!({"@type":"messages","total_count":1,"messages":[row]});
        }
        "getChatHistory" if request["chat_id"] == CHAT + 200 => {
            let mut row = message(40, "A conversation outside the loaded chat list.", false);
            row["chat_id"] = json!(CHAT + 200);
            reply = json!({"@type":"messages","total_count":1,"messages":[row]});
        }
        "getChatHistory" if matches!(request["chat_id"].as_i64(), Some(chat) if matches!(chat - CHAT, 510 | 511)) => {
            let chat = request["chat_id"].as_i64().unwrap();
            let messages: Vec<_> = [213, 212, 209, 200].into_iter().map(|id| {
                let mut row = message(id, "", false);
                row["chat_id"] = json!(chat);
                row["can_be_saved"] = json!(true);
                row["is_channel_post"] = json!(chat == CHAT + 510);
                row["content"] = forward_fixture_content(200).unwrap();
                if id == 213 {
                    row["topic_id"] = json!({"@type":"messageTopicThread","message_thread_id":24});
                }
                row
            }).collect();
            reply = json!({"@type":"messages","total_count":messages.len(),"messages":messages});
        }
        "getChatHistory" => {
            let from = request["from_message_id"].as_i64().unwrap_or(0);
            let offset = request["offset"].as_i64().unwrap_or(0);
            let earlier = || message(10, "This is an earlier fixture message.", false);
            let messages = match (from, offset) {
                (target, offset) if offset < 0 => {
                    eprintln!("Offline fixture requested surrounding history.");
                    let target_message = match target {
                        5 => message(5, "Archive beacon older result", false),
                        7 => message(7, "Archive beacon first result", false),
                        10 => earlier(),
                        20 => message(20, "Verify sending and paging without an account.", false),
                        30 => message(
                            30,
                            "A synthetic conversation from the offline fixture.",
                            false,
                        ),
                        32 => document(32, 81, "offline-fixture.txt", DOCUMENT.len(), false),
                        34 => document(34, 82, "cancel-fixture.txt", DOCUMENT.len(), false),
                        _ => message(target, "A synthetic surrounding message.", false),
                    };
                    if target == 10 {
                        vec![
                            message(30, "A synthetic surrounding message.", false),
                            message(20, "Verify sending and paging without an account.", false),
                            target_message,
                        ]
                    } else {
                        vec![target_message, earlier()]
                    }
                }
                (0, _) => {
                    let mut initial: Vec<_> = (40..=47)
                        .rev()
                        .map(|id| message(id, &format!("Cloud history entry {id}"), false))
                        .collect();
                    initial.extend([
                        document(34, 82, "cancel-fixture.txt", DOCUMENT.len(), false),
                        document(32, 81, "offline-fixture.txt", DOCUMENT.len(), false),
                        message(
                            30,
                            "A synthetic conversation from the offline fixture.",
                            false,
                        ),
                        message(20, "Verify sending and paging without an account.", false),
                    ]);
                    initial
                }
                (20, _) => vec![
                    message(20, "Verify sending and paging without an account.", false),
                    earlier(),
                ],
                _ => vec![],
            };
            let mut messages = messages;
            if from == 0 && offset == 0 && std::env::var_os("SYNTRAGRAM_FIXTURE_MEDIA_FORWARD").is_some() {
                messages.splice(0..0, (200..=211).rev().map(|id| {
                    let mut row = message(id, "", false);
                    row["content"] = forward_fixture_content(id).unwrap();
                    row["can_be_saved"] = json!(id != 207);
                    row
                }));
            }

            if from == 0 && offset == 0 {
                messages.splice(0..0, [
                    video_fixture(65, 105, false, true, true),
                    video_fixture(64, 104, false, false, false),
                    video_fixture(63, 103, false, true, false),
                    video_fixture(62, 101, false, true, false),
                ].into_iter().flatten());
            }

            if from == 0
                && offset == 0
                && let Some(root) = std::env::var_os("SYNTRAGRAM_FIXTURE_AUDIO")
                && let Ok(voice) = fs::metadata(PathBuf::from(&root).join("voice.ogg"))
                && let Ok(track) = fs::metadata(PathBuf::from(root).join("track.mp3"))
            {
                messages.splice(
                    0..0,
                    [
                        audio_fixture(55, 99, voice.len() as usize, false, false),
                        audio_fixture(54, 98, track.len() as usize, true, true),
                        audio_fixture(53, 97, voice.len() as usize, false, true),
                    ],
                );
            }
            if from == 0
                && offset == 0
                && let Some(path) = std::env::var_os("SYNTRAGRAM_FIXTURE_PHOTO")
                && let Ok(data) = fs::metadata(path)
            {
                messages.insert(0, photo_fixture(data.len() as usize, false));
                messages.insert(1, photo_fixture(data.len() as usize, true));
            }
            if from == 0
                && offset == 0
                && std::env::var_os("SYNTRAGRAM_FIXTURE_FORMATTED").is_some()
            {
                messages.insert(0, formatted_fixture());
            }
            if from == 0
                && offset == 0
                && let Some(path) = std::env::var_os("SYNTRAGRAM_FIXTURE_IMAGE")
                && let Ok(data) = fs::metadata(path)
            {
                messages.insert(
                    0,
                    document(49, 84, "fixture-preview.png", data.len() as usize, false),
                );
            }
            reply = json!({"@type":"messages","messages":messages,"total_count":13});
        }
        "getMessageAvailableReactions" => {
            let entry = |emoji, premium| json!({"@type":"availableReaction","type":{"@type":"reactionTypeEmoji","emoji":emoji},"needs_premium":premium});
            reply = json!({"@type":"availableReactions","are_tags":false,"unavailability_reason":null,
                "top_reactions":[entry("👍",false),entry("❤️",false),entry("🔥",false),entry("👏",true)],
                "recent_reactions":[],"popular_reactions":[]});
        }
        "addMessageReaction" | "removeMessageReaction" => {
            let add = request["@type"] == "addMessageReaction";
            let emoji = request["reaction_type"]["emoji"]
                .as_str()
                .unwrap_or_default();
            let choice = match emoji {
                "👍" => Some(0),
                "❤️" => Some(1),
                _ => None,
            };
            if request["message_id"] == 47
                && let Some(choice) = choice
            {
                REACTIONS.lock().unwrap()[choice] = add;
                event(
                    json!({"@type":"updateMessageInteractionInfo","chat_id":CHAT,"message_id":47,"interaction_info":reaction_counts()}),
                );
                eprintln!(
                    "Offline fixture confirmed {} reaction.",
                    if add { "add" } else { "remove" }
                );
            } else {
                reply =
                    json!({"@type":"error","code":400,"message":"non-mutating fixture rejection"});
            }
        }
        "getChatPinnedMessage" => {
            if request["chat_id"] == CHAT && std::env::var_os("SYNTRAGRAM_FIXTURE_PINS").is_some() {
                let current = *PINNED_MESSAGE.lock().unwrap();
                reply = message(current, &format!("Cloud history entry {current}"), false);
            } else {
                reply = json!({"@type":"error","code":404,"message":"No fixture pin"});
            }
        }
        "pinChatMessage" | "unpinChatMessage" => {
            let pinned = request["@type"] == "pinChatMessage";
            let id = request["message_id"].as_i64().unwrap_or_default();
            if std::env::var_os("SYNTRAGRAM_FIXTURE_PINS").is_some()
                && request["chat_id"] == CHAT
                && id == 47
                && (!pinned
                    || (request["disable_notification"] == true
                        && request["only_for_self"] == false))
            {
                *PINNED_MESSAGE.lock().unwrap() = if pinned { id } else { 10 };
                event(
                    json!({"@type":"updateMessageIsPinned","chat_id":CHAT,"message_id":id,"is_pinned":pinned}),
                );
                eprintln!(
                    "Offline fixture confirmed {} message.",
                    if pinned { "pin" } else { "unpin" }
                );
            } else {
                reply = json!({"@type":"error","code":403,"message":"Fixture pin denied"});
                eprintln!("Offline fixture rejected message pin change.");
            }
        }
        "getMessageProperties" => {
            reply = json!({"@type":"messageProperties","can_be_replied":true,
            "can_be_pinned":matches!(request["message_id"].as_i64(), Some(46 | 47)) && std::env::var_os("SYNTRAGRAM_FIXTURE_PINS").is_some(),
            "can_be_edited":true,"can_be_deleted_only_for_self":true,"can_be_deleted_for_all_users":true,
            "can_be_forwarded": (request["message_id"] == 47
                || (std::env::var_os("SYNTRAGRAM_FIXTURE_MEDIA_FORWARD").is_some()
                    && matches!(request["message_id"].as_i64(), Some(200..=211 | 213))))
                && std::env::var_os("SYNTRAGRAM_FIXTURE_FORWARD").is_some(),
            "has_protected_content_by_other_user":request["message_id"] == 209})
        }
        "forwardMessages" => {
            let destination = request["chat_id"].as_i64().unwrap();
            let source = request["message_ids"][0].as_i64().unwrap();
            assert_eq!(request["message_ids"], json!([source]));
            let origin = request["from_chat_id"].as_i64().unwrap();
            assert_eq!(request["send_copy"], false);
            assert_eq!(request["remove_caption"], false);
            assert!(request["options"].is_null());
            assert!(request["topic_id"].is_null());
            assert!(matches!(source, 47 | 200..=205 | 211));
            if origin == CHAT {
                assert!(matches!(destination - CHAT, 90 | 91) || (destination == CHAT+93 && source == 47));
            } else {
                assert_eq!(source, 200);
                assert!(matches!(origin - CHAT, 510 | 511));
                assert!(matches!(destination - CHAT, 90 | 512 | 516));
            }
            if let Some(path) = std::env::var_os("SYNTRAGRAM_FIXTURE_FORWARD_LOG") {
                let mut log = fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
                if origin == CHAT {
                    writeln!(log, "{source} {destination}").unwrap();
                } else {
                    writeln!(log, "{origin} {source} {destination}").unwrap();
                }
            }
            if destination == CHAT + 91 {
                reply = json!({"@type":"error","code":403,"message":"fixture destination denied"});
                eprintln!("Offline fixture rejected forward.");
            } else {
                let temporary = 600 + source * 2;
                let mut pending = message(temporary, "", true);
                pending["content"] = forward_fixture_content(source).unwrap();
                pending["chat_id"] = json!(destination);
                pending["sending_state"] = json!({"@type":"messageSendingStatePending","sending_id":0});
                let mut delivered = pending.clone();
                delivered["id"] = json!(temporary + 1);
                delivered["sending_state"] = Value::Null;
                let mut wrong_topic = delivered.clone();
                wrong_topic["topic_id"] = json!({"@type":"messageTopicForum","forum_topic_id":1});
                let mut wrong_chat = delivered.clone();
                wrong_chat["chat_id"] = json!(CHAT + 91);
                event(json!({"@type":"updateMessageSendSucceeded","old_message_id":temporary,"message":wrong_topic}));
                event(json!({"@type":"updateMessageSendSucceeded","old_message_id":temporary,"message":wrong_chat}));
                if source != 211 {
                    event(json!({"@type":"updateMessageSendSucceeded","old_message_id":temporary,"message":delivered}));
                }
                reply = json!({"@type":"messages","total_count":1,"messages":[pending]});
            }
        }
        "sendMessage" if request["chat_id"] == CHAT+500
            && std::env::var_os("SYNTRAGRAM_FIXTURE_FORUM_MEDIA").is_some()
            && request["input_message_content"]["@type"] != "inputMessageText" =>
        {
            let content = &request["input_message_content"];
            let topic = request["topic_id"]["forum_topic_id"].as_i64().unwrap();
            assert_eq!(request["topic_id"], json!({"@type":"messageTopicForum","forum_topic_id":topic}));
            assert!(request["reply_to"].is_null());
            let caption = match &content["caption"] {
                Value::Null => "",
                caption => caption["text"].as_str().unwrap(),
            };
            let (kind, temp, file_id, bytes, outgoing_content) = match content["@type"].as_str().unwrap() {
                "inputMessageDocument" => {
                    assert_eq!(topic, 1);
                    let path = PathBuf::from(content["document"]["document"]["path"].as_str().unwrap());
                    let data = fs::read(&path).unwrap();
                    assert_eq!(data, b"Synthetic forum document");
                    let row = document(801, 281, path.file_name().unwrap().to_str().unwrap(), data.len(), true);
                    ("document", 801, 281, data.len(), row["content"].clone())
                }
                "inputMessagePhoto" => {
                    assert_eq!(topic, 1);
                    let photo = &content["photo"];
                    let data = fs::read(photo["photo"]["path"].as_str().unwrap()).unwrap();
                    assert!(data.starts_with(&[0xff, 0xd8]));
                    ("photo", 802, 282, data.len(), json!({"@type":"messagePhoto","is_secret":false,"has_spoiler":false,
                        "photo":{"sizes":[{"width":photo["width"],"height":photo["height"],"photo":file(282,data.len(),"",0,0)}]},
                        "caption":content["caption"]}))
                }
                "inputMessageVideo" => {
                    assert_eq!(topic, 10);
                    let video = &content["video"];
                    let data = fs::read(video["video"]["path"].as_str().unwrap()).unwrap();
                    assert_eq!(data, fs::read(std::env::var_os("SYNTRAGRAM_FIXTURE_OUTBOUND_VIDEO").unwrap()).unwrap());
                    assert_eq!(video["width"], 160);
                    assert_eq!(video["height"], 90);
                    let serial = if caption == "Interrupted forum video" { 804 } else { 803 };
                    ("video", serial, 283, data.len(), json!({"@type":"messageVideo","is_secret":false,"has_spoiler":false,
                        "video":{"width":160,"height":90,"duration":2,"video":file(283,data.len(),"",0,0)},
                        "caption":content["caption"]}))
                }
                "inputMessageAudio" | "inputMessageVoiceNote" => {
                    let voice = content["@type"] == "inputMessageVoiceNote";
                    let recorded = matches!(caption, "Recorded fixture" | "Interrupted recording");
                    assert!(!recorded || voice);
                    let (label, field, ext, serial) = if voice {
                        assert_eq!(topic, 10);
                        assert_eq!(content["self_destruct_type"], Value::Null);
                        assert_eq!(content["voice_note"]["waveform"], "");
                        assert_eq!(content["voice_note"]["@type"], "inputVoiceNote");
                        let serial = match caption {
                            "Interrupted forum voice" => 807,
                            "Recorded fixture" => 808,
                            "Interrupted recording" => 809,
                            _ => 806,
                        };
                        (if recorded { "recording" } else { "voice" }, "voice_note", "ogg", serial)
                    } else {
                        assert_eq!(topic, 1);
                        assert_eq!(content["audio"]["title"], "");
                        assert_eq!(content["audio"]["performer"], "");
                        assert_eq!(content["audio"]["album_cover_thumbnail"], Value::Null);
                        assert_eq!(content["audio"]["@type"], "inputAudio");
                        ("audio", "audio", "mp3", 805)
                    };
                    assert!(matches!(caption, "Synthetic audio caption" | "Synthetic voice caption" | "Interrupted forum voice" | "Recorded fixture" | "Interrupted recording"));
                    let input = &content[field];
                    assert_eq!(input[field]["@type"], "inputFileLocal");
                    let path = PathBuf::from(input[field]["path"].as_str().unwrap());
                    assert_eq!(path.extension().and_then(|ext| ext.to_str()), Some(ext));
                    let data = fs::read(&path).unwrap();
                    let fixtures = PathBuf::from(std::env::var_os("SYNTRAGRAM_FIXTURE_OUTBOUND_AUDIO").unwrap());
                    let duration = input["duration"].as_u64().unwrap();
                    if recorded {
                        assert_eq!(path.file_name().unwrap(), "voice.ogg");
                        assert!(data.starts_with(b"OggS"));
                        assert!(data.windows(8).any(|bytes| bytes == b"OpusHead"));
                        assert_eq!(duration, 1);
                    } else {
                        assert_eq!(data, fs::read(fixtures.join(format!("outbound.{ext}"))).unwrap());
                        assert!((2..=3).contains(&duration));
                    }
                    let file_id = if voice { 285 } else { 284 };
                    let media = if voice {
                        json!({"@type":"messageVoiceNote","voice_note":{"duration":duration,"voice":file(file_id,data.len(),"",0,0)},"caption":content["caption"]})
                    } else {
                        json!({"@type":"messageAudio","audio":{"duration":duration,"audio":file(file_id,data.len(),"",0,0)},"caption":content["caption"]})
                    };
                    (label, serial, file_id, data.len(), media)
                }
                other => panic!("unexpected forum media: {other}"),
            };
            let log = std::env::var_os("SYNTRAGRAM_FIXTURE_FORUM_MEDIA").unwrap();
            let mut log = fs::OpenOptions::new().create(true).append(true).open(log).unwrap();
            writeln!(log, "{topic} {kind}").unwrap();
            let outgoing = |id, chat, topic| {
                let mut row = message(id,"",true);
                row["chat_id"] = json!(chat);
                row["topic_id"] = json!({"@type":"messageTopicForum","forum_topic_id":topic});
                row["content"] = outgoing_content.clone();
                row
            };
            let mut pending = outgoing(temp,CHAT+500,topic);
            pending["@extra"] = request["@extra"].clone();
            pending["sending_state"] = json!({"@type":"messageSendingStatePending"});
            event(pending);
            event(json!({"@type":"updateFile","file":file(file_id,bytes,"",0,bytes/2)}));
            event(json!({"@type":"updateMessageSendSucceeded","old_message_id":temp,"message":outgoing(temp+20,CHAT+500,20)}));
            event(json!({"@type":"updateMessageSendSucceeded","old_message_id":temp,"message":outgoing(temp+21,CHAT+501,topic)}));
            if !matches!(caption, "Interrupted forum video" | "Interrupted forum voice" | "Interrupted recording") {
                event(json!({"@type":"updateMessageSendSucceeded","old_message_id":temp,"message":outgoing(temp+22,CHAT+500,topic)}));
            }
            eprintln!("Offline fixture verified topic {topic} {kind}.");
            return;
        }
        "sendMessage" if request["chat_id"] == CHAT + 500 => {
            assert_eq!(request["topic_id"], json!({"@type":"messageTopicForum","forum_topic_id":1}));
            assert_eq!(request["reply_to"], json!({"@type":"inputMessageReplyToMessage","message_id":111}));
            let content = &request["input_message_content"];
            assert_eq!(content["@type"], "inputMessageText");
            let text = content["text"]["text"].as_str().unwrap();
            let topic_message = |id, topic| {
                let mut row = message(id, text, true);
                row["chat_id"] = json!(CHAT + 500);
                row["topic_id"] = json!({"@type":"messageTopicForum","forum_topic_id":topic});
                row
            };
            let mut pending = topic_message(125, 1);
            pending["sending_state"] = json!({"@type":"messageSendingStatePending","sending_id":1});
            pending["@extra"] = request["@extra"].clone();
            event(pending);
            event(json!({"@type":"updateMessageSendSucceeded","old_message_id":125,"message":topic_message(126,10)}));
            event(json!({"@type":"updateMessageSendSucceeded","old_message_id":125,"message":topic_message(127,1)}));
            eprintln!("Offline fixture verified a reply scoped to the General topic.");
            return;
        }
        "sendMessage" => {
            let content = &request["input_message_content"];
            if matches!(content["@type"].as_str(), Some("inputMessagePhoto" | "inputMessageDocument" | "inputMessageVideo"))
                && let Some(path) = std::env::var_os("SYNTRAGRAM_FIXTURE_MEDIA_SEND_LOG")
            {
                assert_eq!(request["chat_id"], CHAT);
                assert!(request["topic_id"].is_null());
                assert!(request["reply_to"].is_null());
                let mut log = fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
                writeln!(log, "{}", content["@type"].as_str().unwrap()).unwrap();
            }
            if content["@type"] == "inputMessageVideo" {
                let video = &content["video"];
                let path = video["video"]["path"].as_str().unwrap();
                let data = fs::read(path).unwrap();
                let reference = std::env::var_os("SYNTRAGRAM_FIXTURE_OUTBOUND_VIDEO").unwrap();
                assert_eq!(data, fs::read(reference).unwrap());
                assert_eq!(request["chat_id"], CHAT);
                assert!(request["topic_id"].is_null());
                assert_eq!(video["@type"], "inputVideo");
                assert_eq!(video["video"]["@type"], "inputFileLocal");
                assert_eq!(video["duration"], 2);
                assert_eq!(video["width"], 160);
                assert_eq!(video["height"], 90);
                assert_eq!(video["supports_streaming"], false);
                let caption = content["caption"]["text"].as_str().unwrap();
                assert!(matches!(caption, "Synthetic video caption" | "Reject video" | "Interrupted video"));
                if caption == "Reject video" {
                    event(json!({"@type":"error","code":403,"@extra":request["@extra"]}));
                    return;
                }
                let outgoing = |id| {
                    let mut row = message(id, "", true);
                    row["is_outgoing"] = json!(true);
                    row["content"] = json!({"@type":"messageVideo","is_secret":false,"has_spoiler":false,
                        "video":{"width":160,"height":90,"duration":2,"video":file(160,data.len(),"",0,0)},
                        "caption":content["caption"]});
                    row
                };
                let temporary = if caption == "Interrupted video" { 170 } else { 171 };
                let mut pending = outgoing(temporary);
                pending["@extra"] = request["@extra"].clone();
                pending["sending_state"] = json!({"@type":"messageSendingStatePending"});
                event(pending);
                event(json!({"@type":"updateFile","file":file(160,data.len(),"",0,data.len()/2)}));
                let mut wrong = outgoing(172);
                wrong["topic_id"] = json!({"@type":"messageTopicForum","forum_topic_id":1});
                event(json!({"@type":"updateMessageSendSucceeded","old_message_id":temporary,"message":wrong}));
                let mut wrong = outgoing(173);
                wrong["chat_id"] = json!(CHAT + 90);
                event(json!({"@type":"updateMessageSendSucceeded","old_message_id":temporary,"message":wrong}));
                if caption != "Interrupted video" {
                    event(json!({"@type":"updateMessageSendSucceeded","old_message_id":temporary,"message":outgoing(174)}));
                }
                return;
            }
            if content["@type"] == "inputMessagePhoto" {
                let photo = &content["photo"];
                let caption = content["caption"]["text"].as_str().unwrap_or_default();
                let valid_photo = photo["photo"]["path"].as_str().is_some_and(|path| {
                    fs::read(path).is_ok_and(|bytes| {
                        bytes.starts_with(&[0xff, 0xd8]) && bytes.len() <= 10_000_000
                    })
                });
                if request["chat_id"] != CHAT
                    || photo["@type"] != "inputPhoto"
                    || photo["photo"]["@type"] != "inputFileLocal"
                    || photo["width"].as_u64().unwrap_or_default() == 0
                    || photo["height"].as_u64().unwrap_or_default() == 0
                    || !valid_photo
                    || caption == "Reject fixture photo"
                {
                    reply =
                        json!({"@type":"error","code":400,"message":"Synthetic photo rejection"});
                    reply["@extra"] = request["@extra"].clone();
                    event(reply);
                    eprintln!("Offline fixture rejected photo.");
                    return;
                }
                let outgoing = |id| {
                    let mut row = message(id, "", true);
                    row["can_be_saved"] = json!(true);
                    row["content"] = json!({
                        "@type":"messagePhoto","is_secret":false,"has_spoiler":false,
                        "caption":{"@type":"formattedText","text":caption,"entities":[]},
                        "photo":{"@type":"photo","sizes":[{"@type":"photoSize","width":photo["width"],
                            "height":photo["height"],"photo":file(93,80_000,"",0,0)}]}
                    });
                    row
                };
                let mut pending = outgoing(61);
                pending["sending_state"] = json!({"@type":"messageSendingStatePending"});
                pending["@extra"] = request["@extra"].clone();
                event(pending);
                event(json!({"@type":"updateFile","file":file(93,80_000,"",0,40_000)}));
                event(
                    json!({"@type":"updateMessageSendSucceeded","old_message_id":61,"message":outgoing(62)}),
                );
                eprintln!("Offline fixture confirmed photo.");
                return;
            }
            if content["@type"] == "inputMessageDocument" {
                let path = PathBuf::from(content["document"]["document"]["path"].as_str().unwrap());
                let data = fs::read(&path).unwrap();
                let name = path.file_name().and_then(|n| n.to_str()).unwrap();
                let temporary = if name == "uncertain.txt" { 145 } else { 45 };
                let mut pending = document(temporary, 83, name, data.len(), true);
                pending["sending_state"] =
                    json!({"@type":"messageSendingStatePending","sending_id":1});
                pending["@extra"] = request["@extra"].clone();
                event(pending);
                event(json!({"@type":"updateFile","file":file(83,data.len(),"",0,data.len()/2)}));
                if name == "uncertain.txt" {
                    let mut wrong = document(146, 83, name, data.len(), true);
                    wrong["topic_id"] = json!({"@type":"messageTopicForum","forum_topic_id":1});
                    event(json!({"@type":"updateMessageSendSucceeded","old_message_id":temporary,"message":wrong}));
                    let mut wrong = document(147, 83, name, data.len(), true);
                    wrong["chat_id"] = json!(CHAT + 90);
                    event(json!({"@type":"updateMessageSendSucceeded","old_message_id":temporary,"message":wrong}));
                    return;
                }
                event(
                    json!({"@type":"updateMessageSendSucceeded","old_message_id":45,"message":document(46,83,name,data.len(),true)}),
                );
                eprintln!("Offline fixture accepted a staged attachment.");
                return;
            }
            if let Some(path) = std::env::var_os("SYNTRAGRAM_FIXTURE_SEND_LOG") {
                let mut log = fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .unwrap();
                writeln!(log, "text request").unwrap();
            }
            let text = request["input_message_content"]["text"]["text"]
                .as_str()
                .unwrap_or("");
            let mut pending = message(35, text, true);
            pending["sending_state"] = json!({"@type":"messageSendingStatePending","sending_id":1});
            pending["@extra"] = request["@extra"].clone();
            if text == "Fixture: reject delivery" {
                event(pending);
                let mut failed = message(36, text, true);
                failed["sending_state"] = json!({"@type":"messageSendingStateFailed"});
                event(
                    json!({"@type":"updateMessageSendFailed","old_message_id":35,"message":failed}),
                );
            } else {
                let delivered = json!({"@type":"updateMessageSendSucceeded","old_message_id":35,"message":message(40,text,true)});
                if text == "Fixture: hold delivery" {
                    pending["id"] = json!(48);
                    let mut delivered = delivered;
                    delivered["old_message_id"] = json!(48);
                    delivered["message"]["id"] = json!(49);
                    *HELD_TEXT.lock().unwrap() = Some(delivered);
                    event(pending);
                } else if text == "Fixture: early delivery" {
                    pending["id"] = json!(53);
                    let mut delivered = delivered;
                    delivered["old_message_id"] = json!(53);
                    delivered["message"]["id"] = json!(54);
                    event(delivered);
                    event(pending);
                } else {
                    event(pending);
                    event(delivered);
                }
            }
            return;
        }
        "editMessageText" => {
            reply = message(
                request["message_id"].as_i64().unwrap_or(40),
                request["input_message_content"]["text"]["text"]
                    .as_str()
                    .unwrap_or(""),
                true,
            );
            reply["edit_date"] = json!(1706936500);
        }
        "deleteMessages" => event(json!({"@type":"updateDeleteMessages","chat_id":CHAT,
            "message_ids":request["message_ids"],"is_permanent":true,"from_cache":false})),
        "downloadFile" => {
            let file_id = request["file_id"].as_i64().unwrap();
            let input = match file_id {
                84 => std::env::var_os("SYNTRAGRAM_FIXTURE_IMAGE"),
                85 => std::env::var_os("SYNTRAGRAM_FIXTURE_PHOTO"),
                101..=103 => std::env::var_os("SYNTRAGRAM_FIXTURE_VIDEO").map(|root| {
                    PathBuf::from(root).join(if file_id == 102 { "note.mp4" } else { "video.mp4" }).into_os_string()
                }),
                104 | 105 => panic!("protected or spoiler video must remain unavailable"),
                97 | 98 => std::env::var_os("SYNTRAGRAM_FIXTURE_AUDIO").map(|root| {
                    PathBuf::from(root)
                        .join(if file_id == 97 {
                            "voice.ogg"
                        } else {
                            "track.mp3"
                        })
                        .into_os_string()
                }),
                _ => None,
            }
            .and_then(|path| fs::read(path).ok());
            let bytes = input.as_deref().unwrap_or(DOCUMENT);
            eprintln!("Offline fixture downloaded file {file_id}.");
            event(
                json!({"@type":"updateFile","file":file(file_id,bytes.len(),"",bytes.len().div_ceil(2),0)}),
            );
            if file_id == 82 || (file_id == 98 && std::env::var_os("SYNTRAGRAM_SMOKE_AUDIO").is_none()) {
                *HELD_DOWNLOAD.lock().unwrap() = Some(request["@extra"].clone());
                return;
            }
            let path = CACHE
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .join("offline-fixture.txt");
            fs::write(&path, bytes).unwrap();
            reply = file(file_id, bytes.len(), path.to_str().unwrap(), bytes.len(), 0);
            if file_id == 103 {
                reply["@extra"] = request["@extra"].clone();
                *HELD_DOWNLOAD.lock().unwrap() = Some(reply);
                return;
            }
        }
        "cancelDownloadFile" => {
            if let Some(ticket) = HELD_DOWNLOAD.lock().unwrap().take() {
                if ticket.get("@type").is_some_and(|kind| kind == "file") {
                    assert_eq!(request["file_id"], ticket["id"]);
                    event(ticket);
                    eprintln!("Offline fixture returned a late completed file after cancellation.");
                } else {
                    event(json!({"@type":"error","@extra":ticket,"code":400,"message":"fixture canceled"}));
                }
                eprintln!("Offline fixture canceled a requested download.");
            }
        }
        "openMessageContent" => {
            if let Some(path) = std::env::var_os("SYNTRAGRAM_FIXTURE_AUDIO_ACK") {
                assert_eq!(request["chat_id"], CHAT);
                let message = request["message_id"].as_i64().unwrap();
                assert!(matches!(message, 53 | 54));
                let mut log = fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
                writeln!(log, "{message}").unwrap();
            }
            eprintln!("Offline fixture received openMessageContent.");
        }
        "viewMessages" => {
            eprintln!("Offline fixture received viewMessages.");
            event(json!({"@type":"updateChatReadInbox","chat_id":CHAT,
            "last_read_inbox_message_id":30,"unread_count":0}));
        }
        "toggleChatIsPinned" => event(json!({"@type":"updateChatPosition","chat_id":CHAT,
            "position":{"list":request["chat_list"],"order":"9200","is_pinned":request["is_pinned"]}})),
        "logOut" => {
            if std::env::var_os("SYNTRAGRAM_FIXTURE_RELEASE_GATE").is_some() {
                *HELD_LOGOUT.lock().unwrap() = true;
                event(json!({"@type":"ok","@extra":request["@extra"]}));
                event(
                    json!({"@type":"updateConnectionState","state":{"@type":"connectionStateUpdating"}}),
                );
                return;
            }
            finish_logout();
        }
        "close" => auth("authorizationStateClosed"),
        _ => {}
    }
    reply["@extra"] = request["@extra"].clone();
    event(reply);
}

fn finish_logout() {
    if let Some(db) = SESSION_DB.lock().unwrap().as_ref() {
        let _ = fs::remove_file(db.join("fixture-session"));
    }
    eprintln!("Offline fixture logged out the active profile.");
    auth("authorizationStateLoggingOut");
    auth("authorizationStateClosed");
}

#[unsafe(no_mangle)]
pub extern "C" fn td_receive(timeout: f64) -> *const c_char {
    if let Some(path) = std::env::var_os("SYNTRAGRAM_FIXTURE_RELEASE_GATE")
        && let Ok(trigger) = fs::read_to_string(&path)
        && fs::remove_file(path).is_ok()
    {
        match trigger.as_str() {
            "qr-replacement" => synthetic_qr("OFFLINE_FIXTURE_TWO_NOT_A_CREDENTIAL"),
            "qr-old" => synthetic_qr("OFFLINE_FIXTURE_ONE_NOT_A_CREDENTIAL"),
            "qr-invalid" => synthetic_qr("synthetic&invalid"),
            "qr-new" => synthetic_qr("OFFLINE_FIXTURE_THREE_NOT_A_CREDENTIAL"),
            "qr-password" => auth("authorizationStateWaitPassword"),
            "email-issued" => email_code_challenge(),
            "email-late" => auth("authorizationStateWaitEmailAddress"),
            "search-reply" => {
                if let Some(reply) = HELD_SEARCH.lock().unwrap().take() {
                    event(reply);
                }
                event(json!({"@type":"updateChatTitle","chat_id":CHAT,"title":"Offline fixture studio · late reply released"}));
            }
            "deliver" => {
                if let Some(delivered) = HELD_TEXT.lock().unwrap().take() {
                    event(delivered);
                }
            }
            "stale-send" => event(
                json!({"@type":"updateMessageSendSucceeded","old_message_id":80,
                "message":message(81,"Fixture: stale delivery from previous client",true)}),
            ),
            "logout" if std::mem::take(&mut *HELD_LOGOUT.lock().unwrap()) => finish_logout(),
            _ => {}
        }
    }
    // An optional file written by the offline smoke test triggers one synthetic update.
    if let Some(path) = std::env::var_os("SYNTRAGRAM_FIXTURE_ALERT")
        && let Ok(trigger) = fs::read_to_string(&path)
        && fs::remove_file(path).is_ok()
        && let Ok(trigger) = serde_json::from_str::<Value>(&trigger)
        && let Some(mid) = trigger["id"].as_i64()
    {
        let mut row = message(
            mid,
            "Synthetic <preview> & fixture",
            trigger["outgoing"] == true,
        );
        row["date"] = json!(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs()
                .saturating_sub(trigger["age"].as_u64().unwrap_or(0))
        );
        row["can_be_saved"] = json!(true);
        event(json!({"@type":"updateNewMessage","message":row}));
    }
    let packet = EVENTS.lock().unwrap().pop_front();
    if packet.is_none() {
        thread::sleep(Duration::from_secs_f64(timeout.clamp(0.0, 0.1)));
    }
    LAST.with(|last| {
        *last.borrow_mut() = packet;
        last.borrow()
            .as_ref()
            .map_or(std::ptr::null(), |packet| packet.as_ptr())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn td_execute(bytes: *const c_char) -> *const c_char {
    let request: Value =
        serde_json::from_slice(unsafe { CStr::from_ptr(bytes) }.to_bytes()).unwrap();
    let result = match request["@type"].as_str() {
        Some("getOption") if request["name"] == "version" => {
            let version =
                std::env::var("SYNTRAGRAM_FIXTURE_VERSION").unwrap_or_else(|_| "1.8.72".into());
            json!({"@type":"optionValueString","value":version})
        }
        Some("setLogVerbosityLevel") => json!({"@type":"ok"}),
        _ => return std::ptr::null(),
    };
    LAST.with(|last| {
        *last.borrow_mut() = Some(CString::new(result.to_string()).unwrap());
        last.borrow().as_ref().unwrap().as_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn td_set_log_message_callback(
    _: c_int,
    _: Option<unsafe extern "C" fn(c_int, *const c_char)>,
) {
}
