//! `bollard`, `kube` and `kube_client`.

use zeroday_ast::{Facts, Library, RUN_PROGRAM, does};

pub fn library() -> Library {
    Library::rust("kube")
        .methods(
            &["kube::Api", "kube::api::Api", "kube_client::Api"],
            &["exec"],
            does(RUN_PROGRAM, 2),
        )
        .methods(&["bollard::Docker"], &["create_exec"], does(RUN_PROGRAM, 2))
}
