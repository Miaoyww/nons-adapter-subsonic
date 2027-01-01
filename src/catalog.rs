use crate::client::{Client, Credentials};
use crate::{Error, Host, PlaybackSettings, Result, SOURCE};
use serde_json::{json, Value};

const MAX_LOCAL_RESULTS: usize = 10_000;
const EMPTY_LIST: &[Value] = &[];

pub fn read_track(host: &impl Host, request: &Value) -> Result<Value> {
    let reference = &request["reference"];
    if reference["source"] != SOURCE || reference["kind"] != "track" {
        return Err(Error::new("invalidData", "track.reference"));
    }
    let id = id_text(&reference["id"]).ok_or_else(|| Error::new("invalidData", "track.id"))?;
    let credentials = Credentials::load(host)?;
    let response = Client::new(host, &credentials).get("getSong", &[("id", id.clone())])?;
    let song = response
        .get("song")
        .ok_or_else(|| Error::new("invalidData", "track.song"))?;
    track_from_song(song, Some(&id))
}

pub fn resolve_cover(host: &impl Host, request: &Value) -> Result<Value> {
    let reference = request["reference"]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 2048)
        .ok_or_else(|| Error::new("invalidData", "cover.reference"))?;
    let size = match request["size"].as_str().unwrap_or("original") {
        "small" => Some("128"),
        "normal" => Some("256"),
        "large" => Some("512"),
        "exlarge" => Some("1024"),
        "original" => None,
        _ => return Err(Error::new("invalidData", "cover.size")),
    };
    let credentials = Credentials::load(host)?;
    let mut params = vec![("id", reference.to_owned())];
    if let Some(size) = size {
        params.push(("size", size.to_owned()));
    }
    let url = Client::new(host, &credentials).signed_url("getCoverArt", &params, false)?;
    Ok(json!({"url": url, "headers": []}))
}

pub fn resolve_playback(
    host: &impl Host,
    request: &Value,
    settings: &PlaybackSettings,
) -> Result<Value> {
    let reference = &request["track"];
    if reference["source"] != SOURCE || reference["kind"] != "track" {
        return Err(Error::new("invalidData", "playback.reference"));
    }
    let id = id_text(&reference["id"]).ok_or_else(|| Error::new("invalidData", "playback.id"))?;
    let credentials = Credentials::load(host)?;
    let url = Client::new(host, &credentials).stream_url(&id, settings.max_bitrate)?;
    let quality = if settings.max_bitrate == 0 {
        "原始文件".to_owned()
    } else {
        format!("MP3 {} kbps", settings.max_bitrate)
    };
    Ok(json!({
        "metadata":{
            "actualQuality":quality,
            "extent":{"kind":"full"},
            "expiresAtMs":null
        },
        "url":url,
        "headers":[]
    }))
}

pub fn business(host: &impl Host, request: &Value, _: PlaybackSettings) -> Result<Value> {
    let operation = request["operation"]
        .as_str()
        .ok_or_else(|| Error::new("invalidData", "business.operation"))?;
    match operation {
        "search" => search(host, request),
        "suggestions" => suggestions(host, request),
        "detail" => detail(host, request),
        "tracks" => entity_tracks(host, request, &request["entity"]),
        "artistAlbums" => artist_albums(host, request),
        "artistTracks" => artist_tracks(host, request),
        "trackInformation" => track_information(host, request),
        "librarySummary" => library_summary(host),
        "libraryCollections" => library_collections(host, request),
        "libraryTracks" => library_tracks(host, request),
        "history" => Ok(tracks_page(Vec::new(), None, Some(0))),
        "favorites" => Ok(json!({
            "type":"favorites",
            "data":favorite_tracks(host)?.into_iter().map(|song| {
                track_reference(&song).unwrap_or(Value::Null)
            }).filter(|value| !value.is_null()).collect::<Vec<_>>()
        })),
        "favoritesPage" => favorites_page(host, request),
        "favoritesTracks" => favorites_tracks(host, request),
        "setFavorite" => set_favorite(host, request),
        _ => Err(Error::new("unsupported", "business.operation")),
    }
}

fn search(host: &impl Host, request: &Value) -> Result<Value> {
    let keyword = request["keyword"]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 256)
        .ok_or_else(|| Error::new("invalidData", "search.keyword"))?;
    let kind = request["kind"]
        .as_str()
        .ok_or_else(|| Error::new("invalidData", "search.kind"))?;
    let (offset, limit) = page_request(&request["page"])?;
    let credentials = Credentials::load(host)?;
    if kind == "playlist" {
        let playlists = list_playlists(host, &credentials)?;
        let needle = keyword.to_lowercase();
        let matches = playlists
            .into_iter()
            .filter(|playlist| {
                playlist["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&needle)
            })
            .collect::<Vec<_>>();
        return Ok(entities_page(
            local_slice(&matches, offset, limit)
                .iter()
                .map(playlist_entity)
                .collect(),
            local_cursor(offset, limit, matches.len()),
        ));
    }
    if !matches!(kind, "track" | "album" | "artist") {
        return Err(Error::new("invalidData", "search.kind"));
    }
    let count = limit.to_string();
    let offset_value = offset.to_string();
    let zero = "0".to_owned();
    let params = match kind {
        "track" => vec![
            ("query", keyword.into()),
            ("songCount", count.clone()),
            ("songOffset", offset_value.clone()),
            ("albumCount", zero.clone()),
            ("artistCount", zero.clone()),
        ],
        "album" => vec![
            ("query", keyword.into()),
            ("albumCount", count.clone()),
            ("albumOffset", offset_value.clone()),
            ("songCount", zero.clone()),
            ("artistCount", zero.clone()),
        ],
        "artist" => vec![
            ("query", keyword.into()),
            ("artistCount", count.clone()),
            ("artistOffset", offset_value.clone()),
            ("songCount", zero.clone()),
            ("albumCount", zero.clone()),
        ],
        _ => unreachable!(),
    };
    let response = Client::new(host, &credentials).get("search3", &params)?;
    let result = response
        .get("searchResult3")
        .ok_or_else(|| Error::new("invalidData", "search.response"))?;
    match kind {
        "track" => {
            let songs = array(result, "song");
            let items = songs
                .iter()
                .map(|song| track_from_song(song, None))
                .collect::<Result<Vec<_>>>()?;
            Ok(tracks_page(
                items,
                page_cursor(offset, limit, songs.len()),
                None,
            ))
        }
        "album" => {
            let albums = array(result, "album");
            Ok(entities_page(
                albums.iter().map(album_entity).collect(),
                page_cursor(offset, limit, albums.len()),
            ))
        }
        "artist" => {
            let artists = array(result, "artist");
            Ok(entities_page(
                artists.iter().map(artist_entity).collect(),
                page_cursor(offset, limit, artists.len()),
            ))
        }
        _ => unreachable!(),
    }
}

fn suggestions(host: &impl Host, request: &Value) -> Result<Value> {
    let keyword = request["keyword"]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Error::new("invalidData", "suggestions.keyword"))?;
    let credentials = Credentials::load(host)?;
    let response = Client::new(host, &credentials).get(
        "search3",
        &[
            ("query", keyword.into()),
            ("songCount", "5".into()),
            ("artistCount", "3".into()),
            ("albumCount", "3".into()),
        ],
    )?;
    let result = response
        .get("searchResult3")
        .ok_or_else(|| Error::new("invalidData", "suggestions.response"))?;
    let mut values = Vec::new();
    for key in ["song", "artist", "album"] {
        for item in array(result, key) {
            if let Some(name) = item
                .get(if key == "song" { "title" } else { "name" })
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                if !values.iter().any(|value| value == name) {
                    values.push(name.to_owned());
                }
                if values.len() == 5 {
                    return Ok(json!({"type":"suggestions","data":values}));
                }
            }
        }
    }
    Ok(json!({"type":"suggestions","data":values}))
}

fn detail(host: &impl Host, request: &Value) -> Result<Value> {
    let entity = &request["entity"];
    let kind = entity["kind"]
        .as_str()
        .ok_or_else(|| Error::new("invalidData", "detail.kind"))?;
    let id = id_text(&entity["id"]).ok_or_else(|| Error::new("invalidData", "detail.id"))?;
    let credentials = Credentials::load(host)?;
    let client = Client::new(host, &credentials);
    match kind {
        "album" => {
            let response = client.get("getAlbum", &[("id", id)])?;
            let album = response
                .get("album")
                .ok_or_else(|| Error::new("invalidData", "detail.album"))?;
            Ok(json!({
                "type":"detail",
                "data":{
                    "item":album_entity(album),
                    "description":album.get("notes"),
                    "albumCount":null
                }
            }))
        }
        "artist" => {
            let response = client.get("getArtist", &[("id", id)])?;
            let artist = response
                .get("artist")
                .ok_or_else(|| Error::new("invalidData", "detail.artist"))?;
            Ok(json!({
                "type":"detail",
                "data":{
                    "item":artist_entity(artist),
                    "description":null,
                    "albumCount":artist.get("albumCount").and_then(Value::as_u64)
                }
            }))
        }
        "playlist" => {
            let response = client.get("getPlaylist", &[("id", id)])?;
            let playlist = response
                .get("playlist")
                .ok_or_else(|| Error::new("invalidData", "detail.playlist"))?;
            Ok(json!({
                "type":"detail",
                "data":{
                    "item":playlist_entity(playlist),
                    "description":playlist.get("comment"),
                    "albumCount":null
                }
            }))
        }
        _ => Err(Error::new("invalidData", "detail.kind")),
    }
}

fn entity_tracks(host: &impl Host, request: &Value, entity: &Value) -> Result<Value> {
    let kind = entity["kind"]
        .as_str()
        .ok_or_else(|| Error::new("invalidData", "tracks.kind"))?;
    let id = id_text(&entity["id"]).ok_or_else(|| Error::new("invalidData", "tracks.id"))?;
    let (offset, limit) = page_request(&request["page"])?;
    let credentials = Credentials::load(host)?;
    match kind {
        "album" => {
            let songs = album_songs(host, &credentials, &id)?;
            local_tracks_page(&songs, offset, limit)
        }
        "playlist" => {
            let response = Client::new(host, &credentials).get("getPlaylist", &[("id", id)])?;
            let playlist = response
                .get("playlist")
                .ok_or_else(|| Error::new("invalidData", "playlist.response"))?;
            // local_tracks_page performs the single raw-song → track conversion,
            // so hand it the raw entries; pre-converting here would run the
            // mapping twice and fail on the missing song.id field.
            local_tracks_page(array(playlist, "entry"), offset, limit)
        }
        "artist" => {
            let response = Client::new(host, &credentials).get("getArtist", &[("id", id)])?;
            let albums = response
                .get("artist")
                .map(|artist| array(artist, "album"))
                .unwrap_or(EMPTY_LIST);
            let mut songs = Vec::new();
            for album in albums {
                if let Some(album_id) = id_text(&album["id"]) {
                    songs.extend(album_songs(host, &credentials, &album_id)?);
                }
            }
            local_tracks_page(&songs, offset, limit)
        }
        _ => Err(Error::new("invalidData", "tracks.kind")),
    }
}

fn artist_albums(host: &impl Host, request: &Value) -> Result<Value> {
    let id =
        id_text(&request["artist"]["id"]).ok_or_else(|| Error::new("invalidData", "artist.id"))?;
    let (offset, limit) = page_request(&request["page"])?;
    let credentials = Credentials::load(host)?;
    let response = Client::new(host, &credentials).get("getArtist", &[("id", id)])?;
    let albums = response
        .get("artist")
        .map(|artist| array(artist, "album"))
        .unwrap_or(EMPTY_LIST);
    Ok(entities_page(
        local_slice(albums, offset, limit)
            .iter()
            .map(album_entity)
            .collect(),
        local_cursor(offset, limit, albums.len()),
    ))
}

fn artist_tracks(host: &impl Host, request: &Value) -> Result<Value> {
    let id =
        id_text(&request["artist"]["id"]).ok_or_else(|| Error::new("invalidData", "artist.id"))?;
    let (offset, limit) = page_request(&request["page"])?;
    let credentials = Credentials::load(host)?;
    let response = Client::new(host, &credentials).get("getArtist", &[("id", id)])?;
    let albums = response
        .get("artist")
        .map(|artist| array(artist, "album"))
        .unwrap_or(EMPTY_LIST);
    let mut songs = Vec::new();
    for album in albums {
        if let Some(album_id) = id_text(&album["id"]) {
            songs.extend(album_songs(host, &credentials, &album_id)?);
        }
    }
    local_tracks_page(&songs, offset, limit)
}

fn track_information(host: &impl Host, request: &Value) -> Result<Value> {
    let id =
        id_text(&request["track"]["id"]).ok_or_else(|| Error::new("invalidData", "track.id"))?;
    let credentials = Credentials::load(host)?;
    let response = Client::new(host, &credentials).get("getSong", &[("id", id)])?;
    let song = response
        .get("song")
        .ok_or_else(|| Error::new("invalidData", "track.song"))?;
    Ok(json!({
        "type":"information",
        "data":{
            "artists":artists_from_song(song),
            "albumReference":album_reference(song),
            "publishedAt":null
        }
    }))
}

fn library_summary(host: &impl Host) -> Result<Value> {
    let credentials = Credentials::load(host)?;
    let starred = Client::new(host, &credentials).get("getStarred2", &[])?;
    let songs = starred
        .get("starred2")
        .map(|value| array(value, "song"))
        .unwrap_or(EMPTY_LIST);
    let liked = parse_songs(&songs[..songs.len().min(100)])?;
    Ok(json!({
        "type":"summary",
        "data":{
            "account":crate::connection::account_record(&credentials),
            "likedPlaylist":null,
            "likedTracks":liked,
            "likedError":null
        }
    }))
}

fn library_tracks(host: &impl Host, request: &Value) -> Result<Value> {
    let (offset, limit) = page_request(&request["page"])?;
    let credentials = Credentials::load(host)?;
    let zero = "0".to_owned();
    let response = Client::new(host, &credentials).get(
        "search3",
        &[
            ("query", String::new()),
            ("songCount", limit.to_string()),
            ("songOffset", offset.to_string()),
            ("albumCount", zero.clone()),
            ("artistCount", zero),
        ],
    )?;
    let result = response
        .get("searchResult3")
        .ok_or_else(|| Error::new("invalidData", "library.response"))?;
    let songs = array(result, "song");
    let items = parse_songs(songs)?;
    Ok(tracks_page(
        items,
        page_cursor(offset, limit, songs.len()),
        None,
    ))
}

fn library_collections(host: &impl Host, request: &Value) -> Result<Value> {
    let kind = request["kind"]
        .as_str()
        .ok_or_else(|| Error::new("invalidData", "collections.kind"))?;
    let filter = request["filter"].as_str().unwrap_or("all");
    let (offset, limit) = page_request(&request["page"])?;
    let credentials = Credentials::load(host)?;
    match kind {
        "album" => {
            let response = Client::new(host, &credentials).get(
                "getAlbumList2",
                &[
                    ("type", "alphabeticalByName".into()),
                    ("size", limit.to_string()),
                    ("offset", offset.to_string()),
                ],
            )?;
            let albums = response
                .get("albumList2")
                .map(|value| array(value, "album"))
                .unwrap_or(EMPTY_LIST);
            Ok(entities_page(
                albums.iter().map(album_entity).collect(),
                page_cursor(offset, limit, albums.len()),
            ))
        }
        "artist" => {
            let artists = list_artists(&credentials, host)?;
            Ok(entities_page(
                local_slice(&artists, offset, limit)
                    .iter()
                    .map(artist_entity)
                    .collect(),
                local_cursor(offset, limit, artists.len()),
            ))
        }
        "playlist" => {
            let mut playlists = list_playlists(host, &credentials)?;
            if matches!(filter, "mine" | "created") {
                playlists.retain(|playlist| {
                    playlist["owner"].as_str() == Some(credentials.username.as_str())
                });
            } else if matches!(filter, "liked" | "collected") {
                playlists.clear();
            }
            Ok(entities_page(
                local_slice(&playlists, offset, limit)
                    .iter()
                    .map(playlist_entity)
                    .collect(),
                local_cursor(offset, limit, playlists.len()),
            ))
        }
        _ => Err(Error::new("invalidData", "collections.kind")),
    }
}

fn favorites_page(host: &impl Host, request: &Value) -> Result<Value> {
    let (offset, limit) = page_request(&request["page"])?;
    let songs = favorite_tracks(host)?;
    let refs = songs.iter().filter_map(track_reference).collect::<Vec<_>>();
    let items = refs
        .iter()
        .skip(offset)
        .take(limit)
        .cloned()
        .collect::<Vec<_>>();
    let cursor = page_cursor(offset, limit, refs.len());
    Ok(json!({"type":"favoritesPage","data":{"items":items,"nextCursor":cursor}}))
}

fn favorites_tracks(host: &impl Host, request: &Value) -> Result<Value> {
    let (offset, limit) = page_request(&request["page"])?;
    let songs = favorite_tracks(host)?;
    local_tracks_page(&songs, offset, limit)
}

fn set_favorite(host: &impl Host, request: &Value) -> Result<Value> {
    let track = &request["track"];
    if track["source"] != SOURCE || track["kind"] != "track" {
        return Err(Error::new("invalidData", "favorite.track"));
    }
    let id = id_text(&track["id"]).ok_or_else(|| Error::new("invalidData", "favorite.id"))?;
    let liked = request["liked"]
        .as_bool()
        .ok_or_else(|| Error::new("invalidData", "favorite.liked"))?;
    let credentials = Credentials::load(host)?;
    Client::new(host, &credentials).get(if liked { "star" } else { "unstar" }, &[("id", id)])?;
    Ok(json!({
        "type":"write",
        "data":{
            "operations":["setFavorite"],
            "entities":[track]
        }
    }))
}

fn favorite_tracks(host: &impl Host) -> Result<Vec<Value>> {
    let credentials = Credentials::load(host)?;
    starred_songs(host, &credentials)
}

fn starred_songs(host: &impl Host, credentials: &Credentials) -> Result<Vec<Value>> {
    let starred = Client::new(host, credentials).get("getStarred2", &[])?;
    Ok(starred
        .get("starred2")
        .map(|value| array(value, "song").to_vec())
        .unwrap_or_default())
}

fn list_artists(credentials: &Credentials, host: &impl Host) -> Result<Vec<Value>> {
    let response = Client::new(host, credentials).get("getArtists", &[])?;
    let indexes = response
        .get("artists")
        .map(|value| array(value, "index"))
        .unwrap_or(EMPTY_LIST);
    Ok(indexes
        .iter()
        .flat_map(|index| array(index, "artist").to_vec())
        .collect())
}

fn list_playlists(host: &impl Host, credentials: &Credentials) -> Result<Vec<Value>> {
    let response = Client::new(host, credentials).get("getPlaylists", &[])?;
    Ok(response
        .get("playlists")
        .map(|value| array(value, "playlist").to_vec())
        .unwrap_or_default())
}

fn album_songs(host: &impl Host, credentials: &Credentials, album_id: &str) -> Result<Vec<Value>> {
    let response = Client::new(host, credentials).get("getAlbum", &[("id", album_id.into())])?;
    let album = response
        .get("album")
        .ok_or_else(|| Error::new("invalidData", "album.response"))?;
    // Raw songs only: callers route them through local_tracks_page, which owns
    // the single raw-song → track conversion.
    Ok(array(album, "song").to_vec())
}

fn parse_songs(songs: &[Value]) -> Result<Vec<Value>> {
    songs
        .iter()
        .map(|song| track_from_song(song, None))
        .collect()
}

fn track_from_song(song: &Value, expected_id: Option<&str>) -> Result<Value> {
    let id = id_text(&song["id"]).ok_or_else(|| Error::new("invalidData", "song.id"))?;
    if expected_id.is_some_and(|expected| expected != id) {
        return Err(Error::new("invalidData", "song.identity"));
    }
    let artists = artists_from_song(song);
    let artist = song
        .get("displayArtist")
        .and_then(Value::as_str)
        .or_else(|| song.get("artist").and_then(Value::as_str))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            let names = artists
                .iter()
                .filter_map(|credit| credit["name"].as_str())
                .collect::<Vec<_>>();
            (!names.is_empty()).then(|| names.join(" / "))
        })
        .unwrap_or_default();
    let title = song
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("未命名歌曲");
    let album = song
        .get("album")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    Ok(json!({
        "reference":{"source":SOURCE,"kind":"track","id":id},
        "title":title,
        "aliases":[],
        "artist":artist,
        "artists":artists,
        "album":album,
        "albumReference":album_reference(song),
        "durationMs":song.get("duration").and_then(Value::as_u64).unwrap_or(0).saturating_mul(1000),
        "cover":cover_from(song),
        "associations":[],
        "lyricIdentifiers":[]
    }))
}

fn artists_from_song(song: &Value) -> Vec<Value> {
    let structured = array(song, "artists");
    if !structured.is_empty() {
        return structured
            .iter()
            .filter_map(|artist| {
                let name = artist.get("name").and_then(Value::as_str)?.trim();
                if name.is_empty() {
                    return None;
                }
                Some(json!({
                    "name":name,
                    "reference":id_text(&artist["id"]).map(artist_reference)
                }))
            })
            .collect();
    }
    let name = song
        .get("displayArtist")
        .and_then(Value::as_str)
        .or_else(|| song.get("artist").and_then(Value::as_str))
        .map(str::trim)
        .filter(|value| !value.is_empty());
    name.map(|name| {
        vec![json!({
            "name":name,
            "reference":id_text(&song["artistId"]).map(artist_reference)
        })]
    })
    .unwrap_or_default()
}

fn album_reference(song: &Value) -> Value {
    id_text(&song["albumId"])
        .map(album_ref)
        .unwrap_or(Value::Null)
}

fn track_reference(song: &Value) -> Option<Value> {
    Some(json!({
        "source":SOURCE,
        "kind":"track",
        "id":id_text(&song["id"])?
    }))
}

fn album_entity(album: &Value) -> Value {
    let id = id_text(&album["id"]).unwrap_or_default();
    let name = album
        .get("name")
        .or_else(|| album.get("album"))
        .or_else(|| album.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("未命名专辑");
    let artist = album
        .get("displayArtist")
        .and_then(Value::as_str)
        .or_else(|| album.get("artist").and_then(Value::as_str))
        .map(str::trim)
        .unwrap_or_default();
    let mut artists = Vec::new();
    if !artist.is_empty() {
        artists.push(json!({
            "name":artist,
            "reference":id_text(&album["artistId"]).map(artist_reference)
        }));
    }
    json!({
        "reference":album_ref(id),
        "name":name,
        "cover":cover_from(album),
        "subtitle":artist,
        "trackCount":album.get("songCount").and_then(Value::as_u64).unwrap_or(0),
        "creator":null,
        "liked":is_starred(album),
        "playCount":album.get("playCount").and_then(Value::as_u64),
        "publishedAt":null,
        "artists":artists
    })
}

fn artist_entity(artist: &Value) -> Value {
    let id = id_text(&artist["id"]).unwrap_or_default();
    let name = artist
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("未知歌手");
    let album_count = artist
        .get("albumCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    json!({
        "reference":artist_reference(id),
        "name":name,
        "cover":cover_from(artist),
        "subtitle":format!("{album_count} 张专辑"),
        "trackCount":0,
        "creator":null,
        "liked":is_starred(artist),
        "playCount":null,
        "publishedAt":null,
        "artists":[]
    })
}

fn playlist_entity(playlist: &Value) -> Value {
    let id = id_text(&playlist["id"]).unwrap_or_default();
    let name = playlist
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("未命名歌单");
    json!({
        "reference":playlist_ref(id),
        "name":name,
        "cover":cover_from(playlist),
        "subtitle":playlist.get("owner").and_then(Value::as_str).unwrap_or_default(),
        "trackCount":playlist.get("songCount").and_then(Value::as_u64).unwrap_or(0),
        "creator":null,
        "liked":false,
        "playCount":null,
        "publishedAt":null,
        "artists":[]
    })
}

fn empty_cover() -> Value {
    json!({"original":"","small":"","normal":"","large":"","exlarge":""})
}

fn cover_from(value: &Value) -> Value {
    match id_text(&value["coverArt"]) {
        Some(id) => json!({"reference":id}),
        None => empty_cover(),
    }
}

fn album_ref(id: String) -> Value {
    json!({"source":SOURCE,"kind":"album","id":id})
}
fn artist_reference(id: String) -> Value {
    json!({"source":SOURCE,"kind":"artist","id":id})
}
fn playlist_ref(id: String) -> Value {
    json!({"source":SOURCE,"kind":"playlist","id":id})
}

fn tracks_page(items: Vec<Value>, next_cursor: Option<String>, total: Option<u64>) -> Value {
    json!({
        "type":"tracks",
        "data":{"items":items,"nextCursor":next_cursor,"total":total,"description":null}
    })
}

fn entities_page(items: Vec<Value>, next_cursor: Option<String>) -> Value {
    json!({"type":"entities","data":{"items":items,"nextCursor":next_cursor}})
}

fn local_tracks_page(songs: &[Value], offset: usize, limit: usize) -> Result<Value> {
    let items = parse_songs(local_slice(songs, offset, limit))?;
    let next = local_cursor(offset, limit, songs.len());
    Ok(tracks_page(items, next, Some(songs.len() as u64)))
}

fn local_slice<T>(items: &[T], offset: usize, limit: usize) -> &[T] {
    if offset >= items.len() {
        &items[items.len()..]
    } else {
        &items[offset..items.len().min(offset.saturating_add(limit))]
    }
}

fn page_request(page: &Value) -> Result<(usize, usize)> {
    let limit = page["limit"]
        .as_u64()
        .filter(|limit| (1..=100).contains(limit))
        .ok_or_else(|| Error::new("invalidData", "page.limit"))? as usize;
    let offset = match page.get("cursor") {
        None | Some(Value::Null) => 0,
        Some(Value::String(cursor)) => cursor
            .strip_prefix("o:")
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|offset| *offset <= MAX_LOCAL_RESULTS)
            .ok_or_else(|| Error::new("invalidData", "page.cursor"))?,
        _ => return Err(Error::new("invalidData", "page.cursor")),
    };
    Ok((offset, limit))
}

fn page_cursor(offset: usize, limit: usize, returned: usize) -> Option<String> {
    (returned == limit).then(|| format!("o:{}", offset.saturating_add(limit)))
}

fn local_cursor(offset: usize, limit: usize, total: usize) -> Option<String> {
    (offset.saturating_add(limit) < total).then(|| format!("o:{}", offset.saturating_add(limit)))
}

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(EMPTY_LIST)
}

fn id_text(value: &Value) -> Option<String> {
    match value {
        Value::String(value) if !value.trim().is_empty() => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn is_starred(value: &Value) -> bool {
    value
        .get("starred")
        .is_some_and(|value| !value.is_null() && value.as_str() != Some(""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Credentials;
    use crate::tests::MockHost;

    fn authenticated_host(song: Value) -> MockHost {
        let credentials = Credentials::new("http://nas.local:4533", "listener", "secret").unwrap();
        let host = MockHost::new().respond(
            "getSong",
            json!({"subsonic-response":{"status":"ok","version":"1.16.1","song":song}}),
        );
        *host.credential.borrow_mut() = credentials.encode().unwrap();
        host
    }

    #[test]
    fn maps_subsonic_song_to_nons_track_and_raw_stream() {
        let host = authenticated_host(json!({
            "id":"song-1",
            "title":"夜航",
            "artist":"示例歌手",
            "artistId":"artist-1",
            "album":"示例专辑",
            "albumId":"album-1",
            "coverArt":"al-1",
            "duration":245,
            "track":2,
            "discNumber":1
        }));
        let track = read_track(
            &host,
            &json!({
                "reference":{"source":"subsonic","kind":"track","id":"song-1"}
            }),
        )
        .unwrap();
        assert_eq!(track["title"], "夜航");
        assert_eq!(track["durationMs"], 245000);
        assert_eq!(track["albumReference"]["id"], "album-1");
        assert_eq!(track["cover"]["reference"], "al-1");
        let typed: nons_music_adapter_sdk::identity::MusicTrack =
            serde_json::from_value(track).unwrap();
        typed.validate(&typed.reference).unwrap();
        let playback = resolve_playback(
            &host,
            &json!({"track":{"source":"subsonic","kind":"track","id":"song-1"}}),
            &PlaybackSettings::default(),
        )
        .unwrap();
        let url = url::Url::parse(playback["url"].as_str().unwrap()).unwrap();
        assert_eq!(url.path(), "/rest/stream");
        let query = url
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(query.get("format").map(|value| value.as_ref()), Some("raw"));
        assert_eq!(
            query.get("maxBitRate").map(|value| value.as_ref()),
            Some("0")
        );
        let cover = resolve_cover(&host, &json!({"reference":"al-1","size":"large"})).unwrap();
        let cover_url = url::Url::parse(cover["url"].as_str().unwrap()).unwrap();
        assert_eq!(cover_url.path(), "/rest/getCoverArt");
        let query = cover_url
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(query.get("id").map(|value| value.as_ref()), Some("al-1"));
        assert_eq!(query.get("size").map(|value| value.as_ref()), Some("512"));
        assert!(!query.contains_key("f"));
        assert_eq!(cover["headers"], json!([]));
    }

    #[test]
    fn search_and_collection_requests_return_host_safe_entities() {
        let credentials = Credentials::new("http://nas.local:4533", "listener", "secret").unwrap();
        let host = MockHost::new()
            .respond(
                "search3",
                json!({"subsonic-response":{"status":"ok","version":"1.16.1","searchResult3":{
                    "song":[{"id":"s1","title":"Song","artist":"Artist","duration":180}],
                    "album":[{"id":"a1","name":"Album","artist":"Artist","songCount":1,"coverArt":"co-1"}],
                    "artist":[{"id":"r1","name":"Artist","albumCount":1}]
                }}}),
            )
            .respond(
                "getAlbumList2",
                json!({"subsonic-response":{"status":"ok","version":"1.16.1","albumList2":{
                    "album":[{"id":"a1","name":"Album","artist":"Artist","songCount":1,"coverArt":"co-1"}]
                }}}),
            );
        *host.credential.borrow_mut() = credentials.encode().unwrap();
        let search_request = json!({"operation":"search","keyword":"song","kind":"track","page":{"cursor":null,"limit":1}});
        let tracks = business(&host, &search_request, PlaybackSettings::default()).unwrap();
        assert_eq!(tracks["type"], "tracks");
        assert_eq!(tracks["data"]["nextCursor"], "o:1");
        let typed =
            serde_json::from_value::<nons_music_adapter_sdk::business::BusinessResponse>(tracks)
                .unwrap();
        typed
            .validate(
                &serde_json::from_value(search_request).unwrap(),
                &nons_music_adapter_sdk::identity::SourceId::try_from(SOURCE.to_owned()).unwrap(),
            )
            .unwrap();
        let album_request = json!({"operation":"libraryCollections","kind":"album","filter":"all","page":{"cursor":null,"limit":30}});
        let albums = business(&host, &album_request, PlaybackSettings::default()).unwrap();
        assert_eq!(albums["data"]["items"][0]["reference"]["id"], "a1");
        assert_eq!(albums["data"]["items"][0]["cover"]["reference"], "co-1");
        let typed =
            serde_json::from_value::<nons_music_adapter_sdk::business::BusinessResponse>(albums)
                .unwrap();
        typed
            .validate(
                &serde_json::from_value(album_request).unwrap(),
                &nons_music_adapter_sdk::identity::SourceId::try_from(SOURCE.to_owned()).unwrap(),
            )
            .unwrap();
    }

    #[test]
    fn media_library_tracks_and_favorites_are_paged_with_metadata() {
        let credentials = Credentials::new("http://nas.local:4533", "listener", "secret").unwrap();
        let host = MockHost::new()
            .respond(
                "search3",
                json!({"subsonic-response":{"status":"ok","version":"1.16.1","searchResult3":{
                    "song":[
                        {"id":"s1","title":"Song 1","artist":"Artist","album":"Album","albumId":"a1","duration":180},
                        {"id":"s2","title":"Song 2","artist":"Artist","album":"Album","albumId":"a1","duration":200}
                    ]
                }}}),
            )
            .respond(
                "getStarred2",
                json!({"subsonic-response":{"status":"ok","version":"1.16.1","starred2":{
                    "song":[{"id":"s2","title":"Song 2","artist":"Artist","duration":200}]
                }}}),
            );
        *host.credential.borrow_mut() = credentials.encode().unwrap();

        let library_request = json!({"operation":"libraryTracks","page":{"cursor":null,"limit":2}});
        let tracks = business(&host, &library_request, PlaybackSettings::default()).unwrap();
        assert_eq!(tracks["type"], "tracks");
        assert_eq!(tracks["data"]["items"][0]["reference"]["id"], "s1");
        assert_eq!(tracks["data"]["items"][0]["title"], "Song 1");
        assert_eq!(tracks["data"]["nextCursor"], "o:2");

        let next_request = json!({"operation":"libraryTracks","page":{"cursor":"o:2","limit":2}});
        let next = business(&host, &next_request, PlaybackSettings::default()).unwrap();
        assert_eq!(next["data"]["items"][0]["reference"]["id"], "s1");

        let favorites_request =
            json!({"operation":"favoritesTracks","page":{"cursor":null,"limit":100}});
        let favorites = business(&host, &favorites_request, PlaybackSettings::default()).unwrap();
        assert_eq!(favorites["type"], "tracks");
        assert_eq!(favorites["data"]["items"][0]["reference"]["id"], "s2");
        assert_eq!(favorites["data"]["items"][0]["title"], "Song 2");
        assert_eq!(favorites["data"]["total"], 1);

        assert!(host
            .urls
            .borrow()
            .iter()
            .any(|url| url.contains("search3") && url.contains("query=&")));
        assert!(host
            .urls
            .borrow()
            .iter()
            .any(|url| url.contains("songOffset=2")));
    }

    // Regression: entity_tracks must hand RAW songs to local_tracks_page, which
    // owns the single raw-song → track conversion. Pre-converting (the previous
    // behaviour) ran the mapping twice and failed with invalidData ("song.id")
    // because converted tracks carry reference.id instead of a bare song.id.
    #[test]
    fn entity_tracks_convert_raw_songs_exactly_once() {
        let credentials = Credentials::new("http://nas.local:4533", "listener", "secret").unwrap();
        let host = MockHost::new()
            .respond(
                "getPlaylist",
                json!({"subsonic-response":{"status":"ok","version":"1.16.1","playlist":{
                    "id":"p1","name":"歌单","owner":"listener","public":true,"songCount":2,
                    "entry":[
                        {"id":"s1","title":"歌一","artist":"歌手","album":"专辑","albumId":"a1","coverArt":"a1","duration":180},
                        {"id":"s2","title":"歌二","artist":"歌手","album":"专辑","albumId":"a1","coverArt":"a1","duration":200}
                    ]
                }}}),
            )
            .respond(
                "getAlbum",
                json!({"subsonic-response":{"status":"ok","version":"1.16.1","album":{
                    "id":"a1","name":"专辑","songCount":1,
                    "song":[{"id":"s1","title":"歌一","artist":"歌手","duration":180}]
                }}}),
            )
            .respond(
                "getArtist",
                json!({"subsonic-response":{"status":"ok","version":"1.16.1","artist":{
                    "id":"r1","name":"歌手","albumCount":1,
                    "album":[{"id":"a1","name":"专辑","songCount":1}]
                }}}),
            );
        *host.credential.borrow_mut() = credentials.encode().unwrap();
        for (kind, id, expected) in [("playlist", "p1", 2usize), ("album", "a1", 1), ("artist", "r1", 1)] {
            let request = json!({
                "operation":"tracks",
                "entity":{"source":SOURCE,"kind":kind,"id":id},
                "page":{"cursor":null,"limit":100}
            });
            let result = business(&host, &request, PlaybackSettings::default())
                .unwrap_or_else(|error| panic!("{kind} tracks must parse: {error:?}"));
            let typed = serde_json::from_value::<nons_music_adapter_sdk::business::BusinessResponse>(
                result,
            )
            .unwrap_or_else(|error| panic!("{kind} response must match the SDK contract: {error}"));
            let nons_music_adapter_sdk::business::BusinessResponse::Tracks(page) = typed else {
                panic!("expected tracks response for {kind}");
            };
            assert_eq!(page.page.items.len(), expected, "{kind} entries must convert once");
        }
    }
}
