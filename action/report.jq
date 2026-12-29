# Turns the issues into notes next to the code ($for is "log"), into a table for
# the page of the run ("summary"), or into "passed" or "failed" ("result").

# Text from the scanned code must not look like a command or like Markdown.
# Nobody sees some letters, and a few of those turn the text after them around.
def plain: gsub("[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f\u00ad\u061c\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]"; "?");
def for_log: plain | gsub("%"; "%25") | gsub("\r"; "%0D") | gsub("\n"; "%0A");
def for_setting: for_log | gsub(":"; "%3A") | gsub(","; "%2C");
# GitHub makes a link out of a name such as www.example.com, but not in code.
def as_code: plain | gsub("[`\\s]+"; " ") | "`\(.)`";
def for_table: plain | gsub("\\s+"; " ") | gsub("(?<sign>[^\\w\\s./-]|_)"; "\\\(.sign)");

# The one in an issue starts at the scanned folder.
def path_in_repo: "\($prefix)\(.path)";
def link:
  "\($code)/\(path_in_repo | split("/") | map(@uri) | join("/"))#L\(.line)";

def is_old: .new == false;
def fails:
  if $fail_on == "never" or is_old then false
  elif .status == "open" then true
  elif .status == "untriaged" then $cannot_ask | not
  else $fail_on == "needs_review" end;

# At most `limit` lines, and how many are missing.
def list(limit; line):
  (.[:limit][] | line), (if length > limit then "\nand \(length - limit) more" else empty end);

# An issue only has a comment and is still here if nobody approved the comment.
def what:
  .message + (if .comment != null then " (a comment ignores this, but it only counts after the merge)" else "" end);
def note: "file=\(path_in_repo | for_setting),line=\(.line),title=\(.rule | for_setting)::\(what | for_log)";
def row: "| \(.status) | \(.rule) | [\(path_in_repo | for_table):\(.line)](\(link)) | \(what | for_table) |";
def table: "| Status | Rule | Where | What |\n|---|---|---|---|", list(50; row);

$manifest[0].new_since as $since
# Nobody has to look at the others.
| map(select(.status | IN("open", "needs_review", "untriaged")))
| sort_by((fails | not), .path, .line)
| if $for == "log" then
    # GitHub only shows ten of each.
    (map(select(fails))[:10][] | "::error \(note)"),
    (map(select((fails or is_old) | not))[:10][] | "::warning \(note)")
  elif $for == "result" then
    # Nobody knows what a dropped issue was, so it counts as open.
    if any(fails) or ($fail_on != "never" and ($since // $manifest[0]).dropped > 0) then "failed" else "passed" end
  else
    "## zeroday\n",
    "Files scanned: \($manifest[0].files_scanned). Issues: \(length)\(
      if $since then ", \($since.issues) of them new since \($since.commit[:7])" else "" end)\(
      if $manifest[0].counts.unlikely > 0 then
        ". Probably wrong, and only in the results: \($manifest[0].counts.unlikely)" else "" end).\n",
    (map(select(is_old | not)) | if length > 0 then table else empty end),
    (map(select(is_old)) | if length > 0 then
      "\n<details><summary>Issues that were there before: \(length)</summary>\n", table, "\n</details>"
    else empty end),
    ($manifest[0].problems | if length > 0 then
      "\n**Not everything could be checked:**\n",
      list(20; "- \(.path | as_code) \(.what | for_table)")
    else empty end)
  end
