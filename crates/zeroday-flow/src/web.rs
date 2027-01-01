//! Web frameworks such as axum, actix, rocket, warp, poem and salvo, all together.
//!
//! `endpoints` finds each function that answers requests, with its address and what is around it.
//! `handlers` knows which code is given to a server, and `visitors` uses that too. `routers`
//! follows a router from there to the outside, and `outside` puts together what is on the way.
//! `behind` tells whether a layer is a login. `chains` reads what a router already has,
//! `own_routes` the methods of a project that add a route, `addresses` a text such as
//! `"/users/{id}"`, and `warp` its filters.

use zeroday_ast::{Endpoint, Framework, Place, Project, Visitors};

use crate::{behind, endpoints, handlers, own_routes, visitors};

/// All of them, since they have most names in common.
#[derive(Debug)]
pub struct Web;

impl Framework for Web {
    fn visitors(&self, project: &Project, is_about_paths: bool) -> Visitors {
        visitors::find(project, is_about_paths)
    }

    fn answers_requests(&self, project: &Project, function: Place) -> bool {
        handlers::answers_requests(project.file(function.file), function.node)
    }

    fn takes_a_handler(&self, project: &Project, call: Place) -> bool {
        own_routes::takes_a_handler(project, call)
    }

    fn only_answers(&self, project: &Project, function: Place, number: usize) -> bool {
        own_routes::only_answers(project, function, number)
    }

    fn endpoints(&self, project: &Project) -> Vec<Endpoint> {
        endpoints::find(project)
    }

    fn is_behind(&self, project: &Project, layer: Place, wanted: &str) -> bool {
        behind::is_behind(project, layer, wanted)
    }

    fn has_input(&self, project: &Project, function: Place, wanted: &str) -> bool {
        behind::has_input(project, function, wanted)
    }
}
