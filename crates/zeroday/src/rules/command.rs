use zeroday_sdk::{
    Example, Findings, Plugin, ProjectCx, Taint, call, method, parse_to_number, web_request_params,
};

/// Reports text from a request that ends up in a command. In a shell, the visitor
/// can then run any program.
///
/// To fix it, start the program without a shell, as in
/// `Command::new("ping").arg(host)`.
pub struct CommandInjection;

const IN_SHELL: &str = "Can text chosen by the user of the program become part of a shell command \
                        line in `matched`?";

impl Plugin for CommandInjection {
    fn id(&self) -> &'static str {
        "command-injection"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let command = Taint::new()
            .source(web_request_params())
            .sink(call("std::process::Command::new").arg(0))
            .sink(method("arg").after("Command::new"))
            .sink(method("args").after("Command::new"))
            .cleaned_by(parse_to_number());
        for route in cx.taint(command) {
            let sink = route.sink();
            if sink.name() == "new" {
                out.report(sink, "a request chooses which program to run")
                    .route(&route);
            } else {
                out.report(sink, "text from a request becomes part of a command")
                    .route(&route)
                    .dismiss_if_no("in_shell", IN_SHELL);
            }
        }
    }

    fn examples(&self) -> Vec<Example> {
        let bug = |code| Example::bug("in_shell", code);
        let safe = |code| Example::safe("in_shell", code);
        vec![
            bug(r#"
fn ping(Query(p): Query<Params>) -> Output {
    let cmd = format!("ping -c 1 {}", p.host);
    Command::new("sh").arg("-c").arg(cmd).output()
}"#),
            bug(r#"
fn convert(Json(body): Json<Job>) -> Output {
    let line = format!("convert {} out.png", body.file);
    Command::new("bash").arg("-c").arg(&line).output()
}"#),
            bug(r#"
fn archive(Json(upload): Json<Upload>) -> Output {
    let name = upload.name.to_string();
    if name.is_empty() { return Output::none(); }
    let script = ["tar czf /tmp/a.tgz", &name].join(" ");
    Command::new("sh").arg("-c").arg(script).output()
}"#),
            // There are other ways to add a command.
            bug(r#"
fn lookup(Query(p): Query<Params>) -> Output {
    let host = p.host.replace(";", "");
    let cmd = format!("nslookup {host}");
    Command::new("sh").arg("-c").arg(cmd).output()
}"#),
            bug(r#"
fn resize(Query(p): Query<Params>) -> Output {
    let script = format!("convert in.png -resize {} out.png", p.size);
    Command::new("/bin/bash").args(["-c", &script]).output()
}"#),
            bug(r#"
fn restart(Json(job): Json<Job>) -> Output {
    let remote = format!("systemctl restart {}", job.service);
    Command::new("ssh").arg("web1").arg(remote).output()
}"#),
            bug(r#"
fn whois(Path(domain): Path<String>) -> Output {
    run(&format!("whois {domain} | grep Registrar"))
}
fn run(line: &str) -> Output {
    Command::new("sh").arg("-c").arg(line).output()
}"#),
            bug(r#"
fn backup(Query(p): Query<Params>) -> Output {
    let mut cmd = Command::new("cmd");
    cmd.arg("/C");
    cmd.arg(format!("copy data.db backups\\{}.db", p.name));
    cmd.output()
}"#),
            safe(
                r#"
fn ping(Query(p): Query<Params>) -> Output {
    Command::new("ping").arg("-c1").arg(&p.host).output()
}"#,
            ),
            safe(
                r#"
fn resize(Json(job): Json<Job>) -> Output {
    let size = format!("{}x{}", job.width, job.height);
    Command::new("convert").args([&job.input, "-resize", &size, &job.output]).output()
}"#,
            ),
            safe(
                r#"
fn log(Path(branch): Path<String>) -> Output {
    git(&["log", "--oneline", "--end-of-options", &branch])
}
fn git(args: &[&str]) -> Output {
    Command::new("git").args(args).output()
}"#,
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    #[test]
    fn examples_fit() {
        check(CommandInjection).examples_fit();
    }

    #[test]
    fn a_program_from_a_request_has_no_question() {
        let code = "use std::process::Command;
            fn f(Query(p): Query<Params>) { Command::new(p.program).arg(\"-v\").output(); }";
        let found = check(CommandInjection).file("src/lib.rs", code).run();
        assert_eq!(found.len(), 1);
        assert!(found[0].questions().is_empty());
    }

    #[test]
    fn other_types_with_these_methods_are_left_alone() {
        let code = "fn f(Query(p): Query<Params>) { App::new(\"x\").arg(p.name); }";
        check(CommandInjection).file("src/lib.rs", code).finds(0);
    }
}
