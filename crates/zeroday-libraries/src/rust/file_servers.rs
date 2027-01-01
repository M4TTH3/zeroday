//! `actix_files`, `axum_extra`, `gotham`, `poem`, `rocket`, `rouille`, `salvo`, `salvo_core`,
//! `salvo_serve_static`, `tower_http` and `warp`.

use zeroday_ast::{Facts, Library, READ_FILE, WRITE_FILE, also_after_a_dot, does};

pub fn library() -> Library {
    Library::rust("file_servers")
        .calls(
            &[
                "actix_files::NamedFile",
                "rocket::fs::NamedFile",
                "salvo::fs::NamedFile",
                "salvo_core::fs::NamedFile",
            ],
            &["builder", "open", "open_async"],
            also_after_a_dot(does(READ_FILE, 0)),
        )
        .calls(
            &[
                "tower_http::services::ServeDir",
                "tower_http::services::ServeFile",
            ],
            &["new", "new_with_mime"],
            does(READ_FILE, 0),
        )
        .calls(&["actix_files::Files"], &["new"], does(READ_FILE, 1))
        .calls(
            &[
                "gotham::handler::DirHandler",
                "gotham::handler::FileHandler",
                "gotham::handler::FileOptions",
                "gotham::handler::assets::DirHandler",
                "gotham::handler::assets::FileHandler",
                "gotham::handler::assets::FileOptions",
                "poem::endpoint::StaticFileEndpoint",
                "poem::endpoint::StaticFilesEndpoint",
                "rocket::fs::FileServer",
                "salvo::serve_static::StaticDir",
                "salvo::serve_static::StaticFile",
                "salvo_serve_static::StaticDir",
                "salvo_serve_static::StaticFile",
            ],
            &["from"],
            also_after_a_dot(does(READ_FILE, 0)),
        )
        .calls(
            &[
                "gotham::handler::DirHandler",
                "gotham::handler::FileHandler",
                "gotham::handler::FileOptions",
                "gotham::handler::assets::DirHandler",
                "gotham::handler::assets::FileHandler",
                "gotham::handler::assets::FileOptions",
                "poem::endpoint::StaticFileEndpoint",
                "poem::endpoint::StaticFilesEndpoint",
                "rocket::fs::FileServer",
                "salvo::serve_static::StaticDir",
                "salvo::serve_static::StaticFile",
                "salvo_serve_static::StaticDir",
                "salvo_serve_static::StaticFile",
            ],
            &["new"],
            does(READ_FILE, 0),
        )
        .methods(
            &[
                "salvo::Response",
                "salvo::http::Response",
                "salvo_core::Response",
                "salvo_core::http::Response",
            ],
            &["send_file"],
            does(READ_FILE, 1),
        )
        .calls(
            &[
                "axum_extra::response::FileStream",
                "axum_extra::response::file_stream::FileStream",
            ],
            &["from_path"],
            also_after_a_dot(does(READ_FILE, 0)),
        )
        .calls(
            &[
                "axum_extra::response::FileStream",
                "axum_extra::response::file_stream::FileStream",
            ],
            &["try_range_response"],
            does(READ_FILE, 0),
        )
        .methods(
            &["poem::web::StaticFileRequest"],
            &["create_response"],
            does(READ_FILE, 1),
        )
        .methods(
            &["rocket::fs::TempFile"],
            &["copy_to", "move_copy_to", "persist_to"],
            does(WRITE_FILE, 1),
        )
        .calls(&["rouille"], &["match_assets"], does(READ_FILE, 1))
        .calls(&["warp::fs"], &["dir", "file"], does(READ_FILE, 0))
}
