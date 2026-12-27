use super::*;
use std::{collections::BTreeMap, io::{BufRead, BufReader, Write}, net::TcpListener, sync::Arc};

/// What a server has: files by their path or id, each with its name, its parent and what is in it (none for a folder).
type Files = Arc<Mutex<BTreeMap<String, (String, String, Option<Vec<u8>>)>>>;

fn param(query: &str, name: &str) -> String {
    url::form_urlencoded::parse(query.as_bytes()).find(|p| p.0 == name).map(|p| p.1.into_owned()).unwrap_or_default()
}

/// All three at once, as far as they are asked. A token is good for a single use, so that it is renewed.
fn server() -> (String, Files) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (files, here, tokens) = (Files::default(), address.clone(), Arc::new(Mutex::new(HashMap::<String, u32>::new())));
    let all = files.clone();
    thread::spawn(move || for stream in listener.incoming().flatten() {
        let (all, here, tokens) = (all.clone(), here.clone(), tokens.clone());
        thread::spawn(move || {
            let mut from = BufReader::new(stream);
            loop {
                let mut line = String::new();
                if from.read_line(&mut line).unwrap_or(0) == 0 { return }
                let mut words = line.split(' ');
                let (method, path) = (words.next().unwrap().to_owned(), words.next().unwrap().to_owned());
                let mut head = HashMap::new();
                loop {
                    let mut line = String::new();
                    from.read_line(&mut line).unwrap();
                    let Some((k, v)) = line.trim_end().split_once(": ") else { break };
                    head.insert(k.to_lowercase(), v.to_owned());
                }
                let mut body = vec![0; head.get("content-length").map_or(0, |n| n.parse().unwrap())];
                from.read_exact(&mut body).unwrap();
                let (path, query) = path.split_once('?').unwrap_or((&path, ""));
                let path = percent_encoding::percent_decode_str(path).decode_utf8().unwrap().into_owned();
                let given: Value = serde_json::from_slice(&body).unwrap_or_default();
                let mut place = String::new();
                let (status, answer): (u16, Vec<u8>) = {
                    let mut all = all.lock().unwrap();
                    let said = |v: Value| (200, v.to_string().into_bytes());
                    let arg: Value = head.get("dropbox-api-arg").map(|a| serde_json::from_str(a).unwrap()).unwrap_or_default();
                    let own = |v: &Value| v["path"].as_str().unwrap().to_owned();
                    let missing = (409, br#"{"error_summary":"path/not_found/.."}"#.to_vec());
                    let split = |p: &str| { let (a, b) = p.rsplit_once('/').unwrap(); (b.to_owned(), a.to_owned()) };
                    let graph = path.strip_prefix("/graph.microsoft.com/v1.0/me/drive/special/approot:").map(str::to_owned);
                    let google = path.strip_prefix("/www.googleapis.com/").and_then(|p| p.split("drive/v3/files").nth(1)).map(|p| p.trim_start_matches('/').to_owned());
                    let authorized = || {
                        let token = head.get("authorization").and_then(|a| a.strip_prefix("Bearer ")).unwrap_or_default().to_owned();
                        let mut tokens = tokens.lock().unwrap();
                        let left = tokens.entry(token).or_default();
                        let good = *left > 0;
                        *left = left.saturating_sub(1);
                        good
                    };
                    if path.ends_with("/token") {
                        let form = String::from_utf8(body.clone()).unwrap();
                        assert_eq!(param(&form, "client_id"), "app");
                        match &*param(&form, "grant_type") {
                            "refresh_token" if param(&form, "refresh_token").starts_with("lasts") => {
                                let new = uuid::Uuid::new_v4().to_string();
                                tokens.lock().unwrap().insert(new.clone(), 5);
                                said(json!({ "access_token": new, "expires_in": 3600, "refresh_token": format!("lasts-{new}") }))
                            }
                            "authorization_code" if param(&form, "code") == "typed" && !param(&form, "code_verifier").is_empty() => said(json!({ "refresh_token": "lasts" })),
                            "urn:ietf:params:oauth:grant-type:device_code" => {
                                let first = tokens.lock().unwrap().insert(param(&form, "device_code"), 0).is_none();
                                if first { (400, br#"{"error":"authorization_pending"}"#.to_vec()) } else { said(json!({ "refresh_token": "lasts" })) }
                            }
                            _ => (400, br#"{"error":"invalid_grant","error_description":"It is no longer good.\r\nTrace: 1"}"#.to_vec()),
                        }
                    } else if path.ends_with("/devicecode") || path.ends_with("/device/code") {
                        said(json!({ "device_code": uuid::Uuid::new_v4().to_string(), "user_code": "AB-CD", "verification_uri": "https://example.com/device", "interval": 0, "expires_in": 60 }))
                    } else if let Some(to) = path.strip_prefix("/session") {
                        // Of a long file: Google's comes at once, Microsoft's in parts.
                        let one = all.get_mut(to).unwrap();
                        let begins = head.get("content-range").is_none_or(|r| r.starts_with("bytes 0-"));
                        if begins { one.2 = Some(body) } else { one.2.as_mut().unwrap().extend(body) }
                        (200, b"{}".to_vec())
                    } else if !authorized() {
                        (401, Vec::new())
                    } else if path.contains("get_current_account") || path.ends_with("/v1.0/me") || path.ends_with("/about") {
                        said(json!({ "email": "me@example.com" }))
                    } else if let Some(what) = path.split("dropboxapi.com/2/files/").nth(1) {
                        let below = |of: &str, p: &str| p.strip_prefix(of).is_some_and(|r| r.starts_with('/'));
                        match what {
                            "upload" => { let p = own(&arg); let (n, f) = split(&p); all.insert(p, (n, f, Some(body))); (200, b"{}".to_vec()) }
                            "download" => all.get(&own(&arg)).map_or(missing, |f| (200, f.2.clone().unwrap())),
                            "get_metadata" => all.get(&own(&given)).map_or(missing, |f| said(json!({ "size": f.2.as_ref().unwrap().len(), "rev": format!("{:?}", f.2.as_ref().unwrap().len()) }))),
                            "delete_v2" => { let p = own(&given); let n = all.len(); all.retain(|k, _| !below(&p, k)); if all.len() == n { missing } else { (200, b"{}".to_vec()) } }
                            "list_folder" => {
                                let p = own(&given);
                                let names: std::collections::BTreeMap<String, bool> = all.keys().filter(|k| below(&p, k)).map(|k| { let r = &k[p.len() + 1..]; (r.split('/').next().unwrap().to_owned(), r.contains('/')) }).collect();
                                if names.is_empty() { missing } else { said(json!({ "entries": names.iter().map(|(n, d)| json!({ ".tag": if *d { "folder" } else { "file" }, "name": n })).collect::<Vec<_>>(), "has_more": false })) }
                            }
                            _ => (400, Vec::new()),
                        }
                    } else if let Some(p) = graph {
                        let below = |of: &str, p: &str| p.strip_prefix(of).is_some_and(|r| r.starts_with('/'));
                        match (&*method, &p) {
                            ("PUT", p) => { let p = p.strip_suffix(":/content").unwrap().to_owned(); let (n, f) = split(&p); all.insert(p, (n, f, Some(body))); (201, b"{}".to_vec()) }
                            ("POST", p) => { let p = p.strip_suffix(":/createUploadSession").unwrap().to_owned(); let (n, f) = split(&p); all.insert(p.clone(), (n, f, Some(Vec::new()))); said(json!({ "uploadUrl": format!("{here}/session{}", plain(&p)) })) }
                            ("DELETE", p) => { all.retain(|k, _| !below(p, k)); (204, Vec::new()) }
                            (_, p) if p.ends_with(":/content") => all.get(p.strip_suffix(":/content").unwrap()).map_or((404, Vec::new()), |f| (200, f.2.clone().unwrap())),
                            (_, p) if p.ends_with(":/children") => {
                                let p = p.strip_suffix(":/children").unwrap();
                                let names: std::collections::BTreeMap<String, bool> = all.keys().filter(|k| below(p, k)).map(|k| { let r = &k[p.len() + 1..]; (r.split('/').next().unwrap().to_owned(), r.contains('/')) }).collect();
                                if names.is_empty() { (404, Vec::new()) } else { said(json!({ "value": names.iter().map(|(n, d)| if *d { json!({ "name": n, "folder": {} }) } else { json!({ "name": n, "file": {} }) }).collect::<Vec<_>>() })) }
                            }
                            (_, p) => all.get(p).map_or((404, Vec::new()), |f| said(json!({ "size": f.2.as_ref().unwrap().len(), "cTag": f.2.as_ref().unwrap().len().to_string() }))),
                        }
                    } else if let Some(id) = google {
                        let new = |all: &mut BTreeMap<String, _>, of: &Value, body| { let id = format!("id{}", all.len()); all.insert(id.clone(), (of["name"].as_str().unwrap().to_owned(), of["parents"][0].as_str().unwrap().to_owned(), body)); id };
                        match (&*method, &*param(query, "uploadType")) {
                            ("POST", "multipart") => {
                                let parts = String::from_utf8_lossy(&body).into_owned();
                                let parts: Vec<&str> = parts.split("--readest-3f9a2c17").collect();
                                let inner = |p: &str| p.split_once("\r\n\r\n").unwrap().1.strip_suffix("\r\n").unwrap().to_owned();
                                said(json!({ "id": new(&mut all, &serde_json::from_str(&inner(parts[1])).unwrap(), Some(inner(parts[2]).into_bytes())) }))
                            }
                            ("POST", "resumable") => { let id = new(&mut all, &given, Some(Vec::new())); place = format!("Location: {here}/session{id}\r\n"); (200, Vec::new()) }
                            ("PATCH", "resumable") => { place = format!("Location: {here}/session{id}\r\n"); (200, Vec::new()) }
                            ("PATCH", _) => { all.get_mut(&id).unwrap().2 = Some(body); (200, b"{}".to_vec()) }
                            ("POST", _) => said(json!({ "id": new(&mut all, &given, None) })),
                            ("DELETE", _) => { all.remove(&id); all.retain(|_, f| f.1 != id); (204, Vec::new()) }
                            _ if id.is_empty() => {
                                let q = param(query, "q");
                                let parent = q.split("' in parents").next().unwrap().rsplit('\'').next().unwrap().to_owned();
                                let name = q.strip_prefix("name = '").map(|q| q.split("' and '").next().unwrap().replace("\\'", "'"));
                                said(json!({ "files": all.iter().filter(|(_, f)| f.1 == parent && name.as_ref().is_none_or(|n| f.0 == *n)).map(|(id, f)| json!({ "id": id, "name": f.0, "mimeType": if f.2.is_none() { FOLDER } else { "x" } })).collect::<Vec<_>>() }))
                            }
                            _ if query.contains("alt=media") => all.get(&id).map_or((404, Vec::new()), |f| (200, f.2.clone().unwrap())),
                            _ => all.get(&id).map_or((404, Vec::new()), |f| said(json!({ "size": f.2.as_ref().unwrap().len().to_string(), "md5Checksum": f.2.as_ref().unwrap().len().to_string() }))),
                        }
                    } else { (400, Vec::new()) }
                };
                let to = from.get_mut();
                write!(to, "HTTP/1.1 {status} X\r\n{place}Content-Length: {}\r\n\r\n", answer.len()).unwrap();
                to.write_all(&answer).unwrap();
                to.flush().unwrap();
            }
        });
    });
    (address, files)
}

#[test]
fn each_drive_keeps_files() {
    for kind in [Kind::Dropbox, Kind::OneDrive, Kind::GoogleDrive] {
        let (server, _) = server();
        let s = Drive { client_id: "app".into(), client_secret: "s".into(), server, ..Drive::default() };
        let asked = There::new(kind, &s).sign_in().unwrap();
        assert_eq!(asked.code.is_none(), kind == Kind::Dropbox);
        let s = There::new(kind, &s).signed_in(&asked, "typed", &|| true).unwrap();
        assert!(s.account == "me@example.com" && s.refresh_token.starts_with("lasts-"), "{s:?}");
        let there = There::new(kind, &s);
        let folder = "/Readest/books/h";
        assert!(matches!(there.list(folder), Err(Trouble::Missing)), "{kind:?}");
        ["/Readest", "/Readest/books", folder].iter().for_each(|f| there.make_folder(f).unwrap());
        let file = format!("{folder}/It's “ä”.epub");
        assert_eq!((there.read(&file).unwrap(), there.head(&file).unwrap()), (None, None));
        there.write(&file, b"one", "text/plain").unwrap();
        there.write(&file, b"three", "text/plain").unwrap();
        assert_eq!((there.read(&file).unwrap().as_deref(), there.head(&file).unwrap().unwrap()), (Some(&b"three"[..]), Head { size: Some(5), etag: Some("5".into()) }), "{kind:?}");
        // A whole book, there and back.
        let (from, to) = (std::env::temp_dir().join(format!("readest-drive-{}", uuid::Uuid::new_v4())), std::env::temp_dir().join(format!("readest-drive-{}", uuid::Uuid::new_v4())));
        fs::write(&from, vec![7u8; 300_000]).unwrap();
        let big = format!("{folder}/big.pdf");
        there.send_file(&big, &from).unwrap();
        There::new(kind, &s).get_file(&big, &to, &|_, _| ()).unwrap();
        assert!(fs::read(&from).unwrap() == fs::read(&to).unwrap());
        let mut names: Vec<String> = there.list(folder).unwrap().into_iter().map(|e| e.name).collect();
        names.sort();
        assert_eq!(names, ["It's “ä”.epub", "big.pdf"]);
        assert!(there.list("/Readest").unwrap()[0].is_folder);
        there.delete_folder(folder).unwrap();
        there.delete_folder(folder).unwrap();
        assert_eq!(there.read(&file).unwrap(), None);
        [from, to].iter().for_each(|f| fs::remove_file(f).unwrap());
        // One that isn't good any more.
        assert_eq!(There::new(kind, &Drive { refresh_token: "old".into(), ..s }).read(&file), Err(Trouble::Refused));
    }
}
