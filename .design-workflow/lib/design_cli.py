#!/usr/bin/env python3
# design — repo-first 设计工作流 CLI。仅依赖 Python 标准库（>= 3.8），Mac 与 Linux/云端通用。
import argparse
import hashlib
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
VENDOR_DIR = ".design-workflow"
SOURCE_REMOTE = os.environ.get("DESIGN_WORKFLOW_REMOTE", "")
VENDOR_ITEMS = ["VERSION", "workflow.json", "bin", "lib", "templates", "rules", "skills"]
AGENTS_BEGIN = "<!-- BEGIN:DESIGN-WORKFLOW (由 design init 维护，勿手改) -->"
AGENTS_END = "<!-- END:DESIGN-WORKFLOW -->"
AGENTS_BLOCK = """## 设计工作流（design-workflow）

- 做 UI / 设计 / 原型 / 视觉评审前，先读 `design/README.md` 与 `.design-workflow/rules/design-workflow.md`。`design/tokens.css` 是唯一 token 源，`design/screens/*.op` 是 UI 真源；OpenDesign 原型只用于验证，不进生产。
- 检查：`.design-workflow/bin/design doctor`（门禁随 `design/manifest.json` 的 `stage` 累积）；导出评审截图：`.design-workflow/bin/design export --flow <id>`；升级：`design sync`。"""
STATE_ALIASES = {
    "empty": ["empty", "空态", "空状态", "无数据"],
    "loading": ["loading", "加载", "skeleton"],
    "error": ["error", "错误", "失败", "异常"],
    "success": ["success", "成功", "完成"],
}
HEX_RE = re.compile(r"(?<![&\w/])#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3,4})\b")
CODE_EXT = {".ts", ".tsx", ".js", ".jsx", ".mjs", ".css", ".scss", ".vue", ".svelte", ".html", ".astro"}
SKIP_DIRS = {"node_modules", ".next", "dist", "build", "out", ".git", VENDOR_DIR, "coverage", ".turbo"}
IMAGE_EXT = {".png", ".jpg", ".jpeg", ".webp"}
OP_CANDIDATES = [
    "/Applications/OpenPencil.app/Contents/MacOS/op",
    str(Path.home() / "Applications/OpenPencil.app/Contents/MacOS/op"),
]


def die(msg, code=2):
    print("design: " + msg, file=sys.stderr)
    sys.exit(code)


def read_json(path):
    with open(path, encoding="utf-8") as fh:
        return json.load(fh)


def write_json(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def load_text(path):
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        return None


def now_iso():
    return datetime.now(timezone.utc).replace(microsecond=0).isoformat()


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def run(cmd, cwd=None, timeout=60):
    try:
        proc = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, timeout=timeout)
        return proc.returncode, proc.stdout.strip(), proc.stderr.strip()
    except (OSError, subprocess.TimeoutExpired) as exc:
        return 127, "", str(exc)


def workflow():
    return read_json(ROOT / "workflow.json")


def contract_of(wf):
    return wf.get("contract") or {}


def overridable_keys(wf):
    """契约里允许被仓库 manifest 覆盖的键。"""
    return list(contract_of(wf).get("overridable_keys") or [])


def contract_overrides_state(ctx):
    """解析仓库级契约覆盖 design/manifest.json → contract_overrides。

    返回 (overrides, problems)：overrides 只含「允许覆盖且取值合法」的键；
    problems 非空说明覆盖本身有问题，doctor 报错（fail closed），不静默忽略。
    """
    raw = ctx["manifest"].get("contract_overrides")
    if raw is None:
        return {}, []
    if not isinstance(raw, dict):
        return {}, ["manifest.contract_overrides 必须是对象"]
    allowed = overridable_keys(ctx["wf"])
    overrides, problems = {}, []
    for key, value in raw.items():
        if key not in allowed:
            problems.append("contract_overrides.%s 不可覆盖（契约允许覆盖: %s）" % (key, ", ".join(allowed) or "无"))
            continue
        if isinstance(value, bool) or not isinstance(value, int) or value < 0:
            problems.append("contract_overrides.%s 必须是非负整数（实际 %r）" % (key, value))
            continue
        overrides[key] = value
    return overrides, problems


def effective_contract(ctx, key):
    """契约生效值：仓库覆盖优先，否则契约默认值。

    没有 contract_overrides 的仓库行为与之前完全一致。
    """
    overrides, _ = contract_overrides_state(ctx)
    if key in overrides:
        return overrides[key], True
    return contract_of(ctx["wf"]).get(key), False


def is_vendored():
    return ROOT.name == VENDOR_DIR


def repo_root(arg):
    if arg:
        return Path(arg).expanduser().resolve()
    code, out, _ = run(["git", "rev-parse", "--show-toplevel"])
    if code == 0 and out:
        return Path(out).resolve()
    if is_vendored():
        return ROOT.parent
    return Path.cwd().resolve()


def source_commit():
    if (ROOT / ".git").exists():
        code, out, _ = run(["git", "-C", str(ROOT), "rev-parse", "HEAD"])
        if code == 0:
            _, dirty, _ = run(["git", "-C", str(ROOT), "status", "--porcelain"])
            return out + ("-dirty" if dirty else "")
    lock = ROOT / "workflow.lock"
    if lock.exists():
        try:
            return read_json(lock).get("source_commit", "unknown")
        except ValueError:
            pass
    return "unknown"


def resolve_op():
    """返回 (路径, 版本)。PATH 上的 op 可能是 1Password CLI，按输出格式甄别。"""
    candidates = []
    if os.environ.get("OPENPENCIL_OP"):
        candidates.append(os.environ["OPENPENCIL_OP"])
    candidates += OP_CANDIDATES
    which = shutil.which("op")
    if which:
        candidates.append(which)
    for cand in candidates:
        if not cand or not os.access(cand, os.X_OK):
            continue
        code, out, _ = run([cand, "--version"], timeout=15)
        if code != 0:
            continue
        try:
            version = json.loads(out).get("version")
        except (ValueError, AttributeError):
            continue  # 1Password CLI 输出纯版本号，不是 OpenPencil
        if version:
            return cand, version
    return None, None


# ---------------------------------------------------------------- init / sync

def vendor(repo):
    dest = repo / VENDOR_DIR
    commit = source_commit()
    if dest.resolve() != ROOT:
        dest.mkdir(parents=True, exist_ok=True)
        ignore = shutil.ignore_patterns("__pycache__", "*.pyc", ".DS_Store")
        for item in VENDOR_ITEMS:
            src, dst = ROOT / item, dest / item
            if dst.is_dir() and not dst.is_symlink():
                shutil.rmtree(dst)
            elif dst.exists() or dst.is_symlink():
                dst.unlink()
            if src.is_dir():
                shutil.copytree(src, dst, ignore=ignore)
            elif src.exists():
                shutil.copy2(src, dst)
    wf = workflow()
    lock = {
        "workflow": wf["name"],
        "workflow_version": wf["version"],
        "source": SOURCE_REMOTE,
        "source_commit": commit,
        "openpencil": wf["openpencil"]["version"],
        "vendored_at": now_iso(),
    }
    write_json(dest / "workflow.lock", lock)
    return lock


def scaffold(repo, product, code_paths, stage):
    tpl = ROOT / "templates" / "project"
    subs = {"{{PRODUCT}}": product, "{{DATE}}": datetime.now().strftime("%Y-%m-%d")}
    created, skipped = [], []
    for src in sorted(tpl.rglob("*")):
        if src.is_dir() or src.name == ".DS_Store":
            continue
        rel = src.relative_to(tpl).as_posix()
        dst = repo / rel
        if dst.exists():
            skipped.append(rel)
            continue
        dst.parent.mkdir(parents=True, exist_ok=True)
        try:
            text = src.read_text(encoding="utf-8")
            for key, value in subs.items():
                text = text.replace(key, value)
            dst.write_text(text, encoding="utf-8")
        except UnicodeDecodeError:
            shutil.copy2(src, dst)
        created.append(rel)
    if "design/manifest.json" in created:
        path = repo / "design" / "manifest.json"
        manifest = read_json(path)
        manifest["product"] = product
        manifest["stage"] = stage
        manifest.setdefault("code", {})["paths"] = code_paths
        legacy = repo / "docs" / "design"
        if legacy.is_dir():
            manifest["sources"] = [
                p.relative_to(repo).as_posix() for p in sorted(legacy.iterdir()) if not p.name.startswith(".")
            ]
        write_json(path, manifest)
    return created, skipped


def upsert_agents_block(repo):
    path = repo / "AGENTS.md"
    block = AGENTS_BEGIN + "\n" + AGENTS_BLOCK + "\n" + AGENTS_END
    text = load_text(path) or ""
    if AGENTS_BEGIN in text and AGENTS_END in text:
        start = text.index(AGENTS_BEGIN)
        end = text.index(AGENTS_END) + len(AGENTS_END)
        new = text[:start] + block + text[end:]
    else:
        new = text.rstrip("\n") + ("\n\n" if text else "") + block + "\n"
    if new == text:
        return False
    path.write_text(new, encoding="utf-8")
    return True


def cmd_init(args):
    repo = repo_root(args.repo)
    if not repo.is_dir():
        die("目录不存在: %s" % repo)
    wf = workflow()
    if args.stage not in wf["stages"]:
        die("未知阶段 %s，可选: %s" % (args.stage, ", ".join(wf["stages"])))
    product = args.product or repo.name
    lock = vendor(repo)
    created, skipped = scaffold(repo, product, args.code or [], args.stage)
    agents = upsert_agents_block(repo) if args.agents_md else False
    print("design init · %s" % repo)
    print("  工作流 %s %s（%s）→ %s/" % (lock["workflow"], lock["workflow_version"], lock["source_commit"][:12], VENDOR_DIR))
    for rel in created:
        print("  + " + rel)
    for rel in skipped:
        print("  = %s（已存在，未覆盖）" % rel)
    if agents:
        print("  ~ AGENTS.md（写入设计工作流指针块）")
    print("下一步：design doctor --repo %s" % repo)
    return 0


def cmd_sync(args):
    repo = repo_root(args.repo)
    if not (repo / VENDOR_DIR / "workflow.lock").exists():
        die("%s 尚未 design init" % repo)
    lock = vendor(repo)
    if AGENTS_BEGIN in (load_text(repo / "AGENTS.md") or ""):
        upsert_agents_block(repo)
    print("design sync · %s → %s %s（%s）" % (repo, lock["workflow"], lock["workflow_version"], lock["source_commit"][:12]))
    return 0


# ---------------------------------------------------------------- checks

def flows(ctx):
    return [f for f in (ctx["manifest"].get("flows") or []) if isinstance(f, dict)]


def op_frames(doc):
    nodes = list(doc.get("children") or [])
    for page in doc.get("pages") or []:
        nodes += page.get("children") or []
    return [n for n in nodes if isinstance(n, dict) and n.get("type") == "frame"]


def op_doc(ctx, flow):
    cache = ctx.setdefault("_op", {})
    rel = flow.get("op")
    if not rel:
        return None, "%s 未指定 op" % flow.get("id")
    if rel not in cache:
        path = ctx["repo"] / rel
        if not path.is_file():
            cache[rel] = (None, "%s 不存在" % rel)
        else:
            try:
                doc = read_json(path)
                cache[rel] = (doc, None) if isinstance(doc, dict) else (None, "%s 不是 JSON 对象" % rel)
            except ValueError as exc:
                cache[rel] = (None, "%s 不是合法 JSON: %s" % (rel, exc))
    return cache[rel]


def chk_op_parse(ctx):
    errs, count = [], 0
    for flow in flows(ctx):
        if flow.get("op") and (ctx["repo"] / flow["op"]).exists():
            count += 1
            _, err = op_doc(ctx, flow)
            if err:
                errs.append(err)
    if errs:
        return False, "；".join(errs)
    return True, ("%d 个 .op 可解析" % count) if count else "尚无 .op 文件"


def chk_direction_chosen(ctx):
    direction = ctx["manifest"].get("direction") or {}
    if direction.get("chosen") and direction.get("decided_by"):
        return True, "已选定方向「%s」（%s）" % (direction["chosen"], direction["decided_by"])
    return False, "manifest.direction.chosen / decided_by 未填（方向由人选定）"


def chk_tokens_complete(ctx):
    text = load_text(ctx["repo"] / "design" / "tokens.css") or ""
    names = re.findall(r"--([A-Za-z0-9_-]+)\s*:", text)
    groups = ctx["wf"]["contract"]["token_groups"]
    missing = [g for g in groups if not any(n == g or n.startswith(g + "-") for n in names)]
    problems = []
    if missing:
        problems.append("缺少 token 组: " + ", ".join(missing))
    if "TODO" in text:
        problems.append("tokens.css 仍有 TODO 占位")
    if problems:
        return False, "；".join(problems)
    return True, "%d 个 token，%s 组齐全" % (len(names), "/".join(groups))


def chk_design_md_complete(ctx):
    text = load_text(ctx["repo"] / "design" / "DESIGN.md") or ""
    heads = [h.strip() for h in re.findall(r"^#{1,4}\s+(.+)$", text, re.M)]
    sections = ctx["wf"]["contract"]["design_md_sections"]
    missing = [s for s in sections if not any(s in h for h in heads)]
    problems = []
    if missing:
        problems.append("DESIGN.md 缺章节: " + "、".join(missing))
    if "TODO" in text:
        problems.append("DESIGN.md 仍有 TODO")
    if problems:
        return False, "；".join(problems)
    return True, "DESIGN.md %d 个必需章节齐全" % len(sections)


def chk_flows_defined(ctx):
    items = flows(ctx)
    if not items:
        return False, "manifest.flows 为空"
    bad = [str(f.get("id") or i) for i, f in enumerate(items) if not (f.get("id") and f.get("name") and f.get("op"))]
    if bad:
        return False, "flow 缺 id/name/op: " + ", ".join(bad)
    return True, "%d 个 flow" % len(items)


def chk_breakpoints_covered(ctx):
    required = ctx["wf"]["contract"]["breakpoints"]
    problems = [] if flows(ctx) else ["无 flow"]
    for flow in flows(ctx):
        doc, err = op_doc(ctx, flow)
        if err:
            problems.append(err)
            continue
        widths = [float(n.get("width") or 0) for n in op_frames(doc)]
        miss = [str(b) for b in required if not any(abs(w - b) <= 1 for w in widths)]
        if miss:
            problems.append("%s 缺断点 %s" % (flow.get("id"), "/".join(miss)))
    if problems:
        return False, "；".join(problems)
    return True, "所有 flow 覆盖 " + "/".join(str(b) for b in required)


def chk_states_covered(ctx):
    required = ctx["wf"]["contract"]["states"]
    problems = [] if flows(ctx) else ["无 flow"]
    for flow in flows(ctx):
        doc, err = op_doc(ctx, flow)
        if err:
            problems.append(err)
            continue
        names = " ".join(str(n.get("name") or "").lower() for n in op_frames(doc))
        miss = [s for s in required if not any(alias in names for alias in STATE_ALIASES.get(s, [s]))]
        if miss:
            problems.append("%s 缺状态 frame: %s" % (flow.get("id"), "/".join(miss)))
    if problems:
        return False, "；".join(problems)
    return True, "所有 flow 覆盖 " + "/".join(required)


def chk_prototype_present(ctx):
    problems = [] if flows(ctx) else ["无 flow"]
    for flow in flows(ctx):
        rel = flow.get("prototype")
        if not rel or not (ctx["repo"] / rel).exists():
            problems.append("%s 缺原型（flow.prototype）" % flow.get("id"))
    if problems:
        return False, "；".join(problems)
    return True, "所有 flow 有原型"


def chk_usability_recorded(ctx):
    need, overridden = effective_contract(ctx, "usability_min_participants")
    need = int(need or 0)
    problems = [] if flows(ctx) else ["无 flow"]
    for flow in flows(ctx):
        usability = flow.get("usability") or {}
        findings = usability.get("findings")
        try:
            participants = int(usability.get("participants") or 0)
        except (TypeError, ValueError):
            participants = 0
        findings_path = (ctx["repo"] / findings) if findings else None
        if participants < need or not findings or not findings_path.exists():
            if need > 0:
                problems.append("%s 需 ≥%d 人可用性测试并记录 findings" % (flow.get("id"), need))
            else:
                problems.append("%s 需记录真实可用性 findings（manifest.flows[].usability.findings 指向真实文件）" % flow.get("id"))
            continue
        if need <= 0 and findings_path.stat().st_size <= 0:
            problems.append("%s 的 findings 文件为空：覆盖为 0 人后仍必须有一份真实记录，不得以空文件充数" % flow.get("id"))
    if problems:
        return False, "；".join(problems)
    if overridden:
        return True, "可用性测试已记录（本仓 contract_overrides.usability_min_participants=%d，不要求真人参与者数）" % need
    return True, "可用性测试已记录"


def chk_contract_overrides(ctx):
    """仓库级契约覆盖自检：非法覆盖直接报错（fail closed）。"""
    overrides, problems = contract_overrides_state(ctx)
    if problems:
        return False, "；".join(problems)
    contract = contract_of(ctx["wf"])
    if not overrides:
        return True, "无仓库级覆盖；契约默认值生效（usability_min_participants=%s）" % contract.get("usability_min_participants")
    return True, "仓库级覆盖生效：" + "，".join(
        "%s=%s（契约默认 %s）" % (k, v, contract.get(k)) for k, v in sorted(overrides.items()))


def chk_exports_fresh(ctx):
    problems = [] if flows(ctx) else ["无 flow"]
    for flow in flows(ctx):
        fid = flow.get("id")
        out = ctx["repo"] / "design" / "exports" / str(fid)
        meta_path = out / "export.json"
        if not meta_path.exists():
            problems.append("%s 未导出（design export --flow %s）" % (fid, fid))
            continue
        try:
            meta = read_json(meta_path)
        except ValueError:
            problems.append("%s 的 export.json 损坏" % fid)
            continue
        if not [p for p in out.iterdir() if p.suffix.lower() in IMAGE_EXT]:
            problems.append("%s 导出目录没有图片" % fid)
        op_path = ctx["repo"] / str(flow.get("op") or "")
        if op_path.is_file() and meta.get("op_sha256") != sha256(op_path):
            problems.append("%s 的 .op 已改动，截图过期" % fid)
    if problems:
        return False, "；".join(problems)
    return True, "截图指纹与 .op 一致"


def chk_handoff_complete(ctx):
    records = ctx["handoff"].get("flows") or {}
    problems = [] if flows(ctx) else ["无 flow"]
    for flow in flows(ctx):
        record = records.get(flow.get("id")) or {}
        review = record.get("review") or {}
        miss = []
        if record.get("status") != "ready":
            miss.append("status=ready")
        if not (review.get("by") and review.get("verdict") == "approved"):
            miss.append("review.by + verdict=approved（人工）")
        codegen = record.get("codegen")
        if not codegen or not (ctx["repo"] / codegen).exists():
            miss.append("codegen 路径")
        if miss:
            problems.append("%s 缺 %s" % (flow.get("id"), "、".join(miss)))
    if problems:
        return False, "；".join(problems)
    return True, "所有 flow 已评审交付"


def walk(base):
    for dirpath, dirnames, filenames in os.walk(base):
        dirnames[:] = [d for d in dirnames if d not in SKIP_DIRS]
        for name in filenames:
            yield Path(dirpath) / name


def chk_no_raw_hex(ctx):
    paths = (ctx["manifest"].get("code") or {}).get("paths") or []
    if not paths:
        return False, "manifest.code.paths 未配置，无法检查实现是否绕过 tokens"
    token_file = (ctx["repo"] / "design" / "tokens.css").resolve()
    hits = {}
    for rel in paths:
        base = ctx["repo"] / rel
        if not base.exists():
            continue
        for path in ([base] if base.is_file() else walk(base)):
            if path.suffix.lower() not in CODE_EXT or path.resolve() == token_file:
                continue
            count = len(HEX_RE.findall(load_text(path) or ""))
            if count:
                hits[path.relative_to(ctx["repo"]).as_posix()] = count
    total = sum(hits.values())
    if not total:
        return True, "%s 中无裸色值" % ", ".join(paths)
    top = sorted(hits.items(), key=lambda kv: -kv[1])[:5]
    return False, "裸色值 %d 处 / %d 个文件；最多：%s" % (total, len(hits), ", ".join("%s(%d)" % kv for kv in top))


CHECKS = {
    "direction_chosen": chk_direction_chosen,
    "tokens_complete": chk_tokens_complete,
    "design_md_complete": chk_design_md_complete,
    "flows_defined": chk_flows_defined,
    "breakpoints_covered": chk_breakpoints_covered,
    "states_covered": chk_states_covered,
    "prototype_present": chk_prototype_present,
    "usability_recorded": chk_usability_recorded,
    "exports_fresh": chk_exports_fresh,
    "handoff_complete": chk_handoff_complete,
    "no_raw_hex": chk_no_raw_hex,
}
ADVISORY = {"no_raw_hex"}  # 未到门禁阶段也作为信息展示（基线）


def cmd_doctor(args):
    repo = repo_root(args.repo)
    wf = workflow()
    results = []

    def add(level, check, message):
        results.append({"level": level, "check": check, "message": message})

    lock_path = repo / VENDOR_DIR / "workflow.lock"
    if not lock_path.exists():
        add("error", "lock", "未找到 %s/workflow.lock，先运行 design init" % VENDOR_DIR)
    else:
        try:
            lock = read_json(lock_path)
            vendored = (load_text(repo / VENDOR_DIR / "VERSION") or "").strip()
            if vendored and vendored != lock.get("workflow_version"):
                add("error", "lock", "vendored 版本 %s 与 lock %s 不一致，运行 design sync" % (vendored, lock.get("workflow_version")))
            else:
                add("ok", "lock", "workflow %s · %s" % (lock.get("workflow_version"), str(lock.get("source_commit"))[:12]))
            if not is_vendored() and wf["version"] != lock.get("workflow_version"):
                add("warn", "lock", "全局 design-workflow 为 %s，本仓锁定 %s；需要时运行 design sync" % (wf["version"], lock.get("workflow_version")))
        except ValueError as exc:
            add("error", "lock", "workflow.lock 不是合法 JSON: %s" % exc)

    missing = [f for f in wf["contract"]["required_files"] if not (repo / f).exists()]
    add("error" if missing else "ok", "files", ("缺少: " + ", ".join(missing)) if missing else "契约文件齐全")

    docs = {"manifest": {}, "handoff": {}}
    for name in docs:
        path = repo / "design" / (name + ".json")
        if path.exists():
            try:
                docs[name] = read_json(path)
            except ValueError as exc:
                add("error", name, "design/%s.json 不是合法 JSON: %s" % (name, exc))
    manifest = docs["manifest"]
    stages = wf["stages"]
    stage = manifest.get("stage", stages[0])
    if stage not in stages:
        add("error", "stage", "未知阶段 %s，可选: %s" % (stage, ", ".join(stages)))
        stage = stages[0]
    index = stages.index(stage)
    active = [c for s in stages[: index + 1] for c in wf["gates"].get(s, [])]
    nxt = stages[index + 1] if index + 1 < len(stages) else None
    upcoming = wf["gates"].get(nxt, []) if nxt else []
    gate_of = {}
    for s in stages:
        for c in wf["gates"].get(s, []):
            gate_of.setdefault(c, s)

    ctx = {"repo": repo, "wf": wf, "manifest": manifest, "handoff": docs["handoff"]}
    ok, message = chk_contract_overrides(ctx)
    add("ok" if ok else "error", "contract", message)
    ok, message = chk_op_parse(ctx)
    add("ok" if ok else "error", "op_files", message)
    later = []
    for name, check in CHECKS.items():
        if name in active:
            fail_level = "error"
        elif name in upcoming:
            fail_level = "warn"
        elif name in ADVISORY:
            fail_level = "info"
        else:
            later.append(name)
            continue
        ok, message = check(ctx)
        if ok:
            add("ok", name, message)
        elif fail_level == "info":
            add("info", name, "基线（%s 阶段起为门禁）：%s" % (gate_of.get(name), message))
        else:
            add(fail_level, name, "[%s 门禁] %s" % (gate_of.get(name), message))

    op_path, op_version = resolve_op()
    pin = wf["openpencil"]["version"]
    if not op_path:
        add("info", "openpencil", "未找到 OpenPencil CLI（可设 OPENPENCIL_OP）；仅 design export 需要")
    elif op_version != pin:
        add("warn", "openpencil", "%s 版本 %s ≠ 锁定 %s" % (op_path, op_version, pin))
    else:
        add("ok", "openpencil", "%s (%s)" % (op_path, op_version))

    errors = sum(r["level"] == "error" for r in results)
    warns = sum(r["level"] == "warn" for r in results)
    failed = errors > 0 or (args.strict and warns > 0)
    if args.json:
        print(json.dumps({"repo": str(repo), "stage": stage, "next_stage": nxt, "errors": errors, "warnings": warns,
                          "passed": not failed, "results": results, "later_gates": later}, ensure_ascii=False, indent=2))
    else:
        symbol = {"ok": "✓", "warn": "!", "error": "✗", "info": "·"}
        print("design doctor · %s · 阶段 %s%s" % (repo.name, stage, ("（下一阶段 %s）" % nxt) if nxt else ""))
        for r in results:
            print("  %s %-20s %s" % (symbol[r["level"]], r["check"], r["message"]))
        if later:
            print("  … 后续阶段门禁：" + ", ".join(later))
        print("结果：%d 错误 · %d 警告%s → %s" % (errors, warns, "（--strict）" if args.strict else "", "未通过" if failed else "通过"))
    return 1 if failed else 0


# ---------------------------------------------------------------- export / op

def free_port():
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def wait_running(base, seconds=30):
    deadline = time.time() + seconds
    while time.time() < deadline:
        code, out, _ = run(base + ["status"], timeout=10)
        if code == 0:
            try:
                if json.loads(out).get("running"):
                    return True
            except ValueError:
                pass
        time.sleep(0.5)
    return False


def cmd_export(args):
    repo = repo_root(args.repo)
    manifest = read_json(repo / "design" / "manifest.json")
    flow = next((f for f in manifest.get("flows") or [] if f.get("id") == args.flow), None)
    if not flow:
        die("manifest 中没有 flow %s" % args.flow)
    op_file = repo / str(flow.get("op") or "")
    if not op_file.is_file():
        die("找不到 %s" % flow.get("op"))
    op_path, op_version = resolve_op()
    if not op_path:
        die("未找到 OpenPencil CLI：Mac 安装 OpenPencil.app；Linux/云端设置 OPENPENCIL_OP")
    if not os.environ.get("OPENPENCIL_DESKTOP_BIN"):
        sibling = Path(op_path).parent / "openpencil-desktop"
        if sibling.is_file():
            os.environ["OPENPENCIL_DESKTOP_BIN"] = str(sibling)
    out = repo / "design" / "exports" / flow["id"]
    out.mkdir(parents=True, exist_ok=True)
    for path in out.iterdir():
        if path.suffix.lower() in IMAGE_EXT:
            path.unlink()
    port = free_port()
    base = [op_path, "--port", str(port)]
    server = subprocess.Popen([op_path, "start", "--headless", "--file", str(op_file), "--port", str(port)],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        if not wait_running(base):
            die("OpenPencil headless 服务未能启动（Linux/云端需设 OPENPENCIL_DESKTOP_BIN 指向 openpencil-desktop）")
        code, stdout, stderr = run(base + ["export-frames", "--output-dir", str(out), "--format", args.format], timeout=300)
        if code != 0:
            die("导出失败: " + (stderr or stdout))
    finally:
        run(base + ["stop"], timeout=30)
        if server.poll() is None:
            server.terminate()
            try:
                server.wait(10)
            except subprocess.TimeoutExpired:
                server.kill()
    images = sorted(p.name for p in out.iterdir() if p.suffix.lower() in IMAGE_EXT)
    write_json(out / "export.json", {
        "flow": flow["id"],
        "op": flow["op"],
        "op_sha256": sha256(op_file),
        "openpencil": op_version,
        "format": args.format,
        "exported_at": now_iso(),
        "files": images,
    })
    print("design export · %s → %s（%d 张）" % (flow["id"], out.relative_to(repo).as_posix(), len(images)))
    return 0


def cmd_op(argv):
    op_path, _ = resolve_op()
    if not op_path:
        die("未找到 OpenPencil CLI：Mac 安装 OpenPencil.app；Linux/云端设置 OPENPENCIL_OP")
    os.execv(op_path, [op_path] + argv)


def cmd_version(_args):
    wf = workflow()
    op_path, op_version = resolve_op()
    print("design-workflow %s（%s，%s）" % (wf["version"], source_commit()[:12], "vendored" if is_vendored() else str(ROOT)))
    print("OpenPencil：%s" % ("%s (%s)" % (op_path, op_version) if op_path else "未找到"))
    return 0


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if argv and argv[0] == "op":
        return cmd_op(argv[1:])
    parser = argparse.ArgumentParser(prog="design", description="repo-first 设计工作流：init / doctor / export / sync / op")
    sub = parser.add_subparsers(dest="cmd")
    p_init = sub.add_parser("init", help="在仓库建立 design/ 契约并 vendored 工作流")
    p_init.add_argument("--repo")
    p_init.add_argument("--product")
    p_init.add_argument("--code", action="append", help="需检查 token 使用的代码目录（可重复）")
    p_init.add_argument("--stage", default="bootstrap")
    p_init.add_argument("--agents-md", action="store_true", help="在仓库 AGENTS.md 写入指针块")
    p_sync = sub.add_parser("sync", help="把 vendored 工作流升级到当前源版本")
    p_sync.add_argument("--repo")
    p_doc = sub.add_parser("doctor", help="按当前阶段检查契约与门禁")
    p_doc.add_argument("--repo")
    p_doc.add_argument("--strict", action="store_true", help="警告也算失败（CI）")
    p_doc.add_argument("--json", action="store_true")
    p_exp = sub.add_parser("export", help="OpenPencil headless 导出 flow 截图")
    p_exp.add_argument("--repo")
    p_exp.add_argument("--flow", required=True)
    p_exp.add_argument("--format", default="png", choices=["png", "jpeg", "webp"])
    sub.add_parser("version", help="显示工作流与 OpenPencil 版本")
    sub.add_parser("op", help="透传调用解析后的 OpenPencil CLI（design op <args>）")
    args = parser.parse_args(argv)
    handlers = {"init": cmd_init, "sync": cmd_sync, "doctor": cmd_doctor, "export": cmd_export, "version": cmd_version}
    if not args.cmd:
        parser.print_help()
        return 0
    return handlers[args.cmd](args)


if __name__ == "__main__":
    sys.exit(main())
