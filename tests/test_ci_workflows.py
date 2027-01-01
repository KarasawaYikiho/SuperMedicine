from __future__ import annotations

from tests.ci_workflow_contract import (
    combined_workflow_source,
    jobs_with_write_permission,
    load_workflow,
    workflow_sources,
)


def test_workflows_are_valid_yaml_with_read_only_defaults() -> None:
    sources = workflow_sources()
    assert sources
    for name in sources:
        workflow = load_workflow(name)
        assert workflow["name"]
        assert workflow["jobs"]
        assert workflow.get("permissions", {}).get("contents") == "read"


def test_only_the_release_publication_job_can_write_repository_contents() -> None:
    assert jobs_with_write_permission() == {("release.yml", "publish-release")}


def test_workflow_set_has_stable_triggers_concurrency_and_timeouts() -> None:
    assert set(workflow_sources()) == {
        "_reusable-opentui.yml",
        "_reusable-python.yml",
        "_reusable-windows-package.yml",
        "ci.yml",
        "nightly.yml",
        "opentui.yml",
        "package-smoke.yml",
        "release.yml",
    }
    ci = load_workflow("ci.yml")
    release = load_workflow("release.yml")
    assert set(ci["on"]) == {"pull_request", "push", "workflow_dispatch"}
    assert "tags" not in ci["on"]["push"]
    assert set(release["on"]) == {"push", "workflow_dispatch", "workflow_run"}
    assert release["on"]["push"]["tags"] == ["Beta*"]
    assert release["on"]["workflow_run"] == {
        "workflows": ["CI"],
        "types": ["completed"],
        "branches": ["master"],
    }

    group = release["concurrency"]["group"]
    assert "github.event.workflow_run.conclusion == 'success'" in group
    assert "github.event.workflow_run.event == 'push'" in group
    assert "github.event.workflow_run.head_repository.full_name == github.repository" in group
    assert "github.run_id" in group

    for name in (
        "ci.yml",
        "nightly.yml",
        "opentui.yml",
        "package-smoke.yml",
        "release.yml",
    ):
        assert "concurrency" in load_workflow(name)
    for name in workflow_sources():
        for job_name, definition in load_workflow(name)["jobs"].items():
            assert "uses" in definition or "timeout-minutes" in definition, (
                name,
                job_name,
            )


def test_workflow_set_preserves_runtime_and_packaging_commands() -> None:
    source = combined_workflow_source()
    for command in (
        "python -m pytest",
        "python -m ruff",
        "python -m mypy",
        "python -m build --outdir wheelhouse",
        "smoke_wheel_install.py",
        "npm ci",
        "oven-sh/setup-bun",
        "npm run opentui:smoke",
        "node tests/test_web_workspace_views.mjs",
        "_pyinstaller_builder.py application",
        "build_gui_exe.py",
        "build_installer_exe.py",
        "build_release_zip.py",
        "actions/upload-artifact",
    ):
        assert command in source


def test_publication_is_tag_only_and_uses_verified_artifact_by_id() -> None:
    release = load_workflow("release.yml")
    jobs = release["jobs"]
    publish = jobs["publish-release"]
    verify = jobs["verify-artifacts"]
    guard = publish["if"]
    assert release["on"]["workflow_dispatch"]["inputs"]["dry_run"]["default"] == "true"
    assert "github.ref_type == 'tag'" in guard
    assert "refs/tags/v" not in guard
    assert "startsWith(github.ref, 'refs/tags/Beta')" in guard
    assert "github.ref_name == needs.validate-tag.outputs.release_label" in guard
    assert "github.event_name == 'push' && github.event.created" in guard
    assert "!github.event.forced" in guard and "!github.event.deleted" in guard
    assert (
        "github.event_name == 'workflow_dispatch' && toJSON(inputs.dry_run) == 'false'"
        in guard
    )
    assert "workflow_run" not in guard
    assert "github.event_name == 'workflow_run'" in jobs["release-dry-run"]["if"]
    assert "GH_TOKEN" not in publish.get("env", {})
    assert [s["name"] for s in publish["steps"] if "GH_TOKEN" in s.get("env", {})] == [
        "Publish verified assets through a new draft Release"
    ]
    for job, upstream in (
        (verify, "needs.build-windows-artifacts.outputs.archive_artifact_id"),
        (publish, "needs.verify-artifacts.outputs.verified_artifact_id"),
    ):
        step = next(
            s for s in job["steps"] if "actions/download-artifact" in s.get("uses", "")
        )
        assert step["with"]["artifact-ids"] == "${{ " + upstream + " }}"
        assert step["with"]["merge-multiple"] == "true"
        assert any(
            s.get("env", {}).get("ARTIFACT_ID") == step["with"]["artifact-ids"]
            for s in job["steps"]
        )
    upload = next(s for s in verify["steps"] if s.get("id") == "verified")
    assert upload["with"]["if-no-files-found"] == "error"
    assert upload["with"]["path"].splitlines() == [
        "release-artifacts/${{ needs.validate-tag.outputs.archive_name }}",
        "release-artifacts/${{ needs.validate-tag.outputs.archive_name }}.sha256",
        "release-artifacts/verification.json",
    ]
    source = workflow_sources()["release.yml"]
    assert "git tag " not in source and "git push " not in source
    assert "${{ github.ref_name }}" not in source
    assert source.count("--report release-artifacts/verification.json") == 2
    assert "python scripts/ci/publish_release.py" in source
    assert "python scripts/ci/verify_release_artifacts.py" in source
    preview = jobs["validate-tag"]["steps"][-1]
    assert preview["env"]["TAG"] == "${{ steps.validate.outputs.release_label }}"
    assert "generate_release_notes.py" in preview["run"] and "--dry-run" in preview["run"]


def test_release_builds_the_exact_successful_ci_source_commit() -> None:
    source = workflow_sources()["release.yml"]
    reusable = load_workflow("_reusable-windows-package.yml")

    assert "github.event.workflow_run.head_sha || github.sha" in source
    assert "github.event.workflow_run.conclusion == 'success'" in source
    assert "github.event.workflow_run.event == 'push'" in source
    assert (
        "github.event.workflow_run.head_repository.full_name == github.repository"
        in source
    )
    assert reusable["on"]["workflow_call"]["inputs"]["source-sha"]["required"] == "true"
    for job in reusable["jobs"].values():
        checkout, identity = job["steps"][:2]
        assert checkout["with"] == {
            "ref": "${{ inputs.source-sha }}",
            "persist-credentials": "false",
        }
        assert identity["env"]["SOURCE_SHA"] == checkout["with"]["ref"]
        assert "git rev-parse HEAD" in identity["run"]


def test_windows_builds_are_parallel_and_assembled_once_by_artifact_id() -> None:
    jobs = load_workflow("_reusable-windows-package.yml")["jobs"]
    assemble = jobs["packaging-smoke"]
    assert set(assemble["needs"]) == {"native", "compatibility"}
    for name in assemble["needs"]:
        job = jobs[name]
        assert "needs" not in job
        assert job["outputs"]["artifact"] == "${{ steps.upload.outputs.artifact-id }}"
        upload = next(step for step in job["steps"] if step.get("id") == "upload")
        assert upload["with"]["name"] == "${{ inputs.artifact-name }}-" + name
        assert upload["with"]["if-no-files-found"] == "error"
    download = next(s for s in assemble["steps"] if "actions/download-artifact" in s.get("uses", ""))
    assert download["with"] == {
        "artifact-ids": "${{ needs.native.outputs.artifact }},${{ needs.compatibility.outputs.artifact }}",
        "merge-multiple": "true",
        "path": "dist",
    }
    assert combined_workflow_source().count("python scripts/ci/build_release_zip.py") == 1
    assert "master" not in load_workflow("package-smoke.yml")["on"]["push"]["branches"]


def test_release_jobs_form_a_validate_build_verify_publish_chain() -> None:
    release = load_workflow("release.yml")
    jobs = release["jobs"]
    assert jobs["release-tests"]["needs"] == ["validate-tag"]
    assert jobs["release-tests"]["if"] == "github.event_name != 'workflow_run'"
    assert jobs["build-windows-artifacts"]["needs"] == ["validate-tag"]
    for name in ("build-windows-artifacts", "release-tests"):
        assert jobs[name]["with"]["source-sha"] == "${{ needs.validate-tag.outputs.source_sha }}"
    assert "needs.release-tests.result == 'success'" in jobs["release-dry-run"]["if"]
    assert "needs.verify-artifacts.result == 'success'" in jobs["release-dry-run"]["if"]
    assert set(jobs["verify-artifacts"]["needs"]) == {
        "validate-tag",
        "build-windows-artifacts",
    }
    assert not any(
        bypass in jobs["publish-release"]["if"]
        for bypass in ("always()", "cancelled()", "failure()")
    )
    assert set(jobs["publish-release"]["needs"]) == {
        "release-tests",
        "validate-tag",
        "verify-artifacts",
    }


def test_ordinary_ci_runs_on_default_branch_and_allows_read_only_dispatch() -> None:
    for name in ("ci.yml", "opentui.yml", "package-smoke.yml"):
        workflow = load_workflow(name)
        assert "workflow_dispatch" in workflow["on"]
        branches = ["main"] if name == "package-smoke.yml" else ["master", "main"]
        assert workflow["on"]["push"] == {"branches": branches}
        assert workflow["permissions"]["contents"] == "read"
    for name in ("ci.yml", "_reusable-python.yml"):
        for job in load_workflow(name)["jobs"].values():
            for step in job.get("steps", []):
                script = step.get("run", "")
                if step.get("shell") == "pwsh" and script.count("python ") > 1:
                    assert "$PSNativeCommandUseErrorActionPreference = $true" in script


def test_windows_smoke_verifies_zip_before_extracting_and_waits_for_gui() -> None:
    package = load_workflow("_reusable-windows-package.yml")
    steps = package["jobs"]["packaging-smoke"]["steps"]
    scripts = [step.get("run", "") for step in steps]
    verify = next(i for i, script in enumerate(scripts) if "verify_release_artifacts.py" in script)
    extract = next(i for i, script in enumerate(scripts) if "Expand-Archive" in script)
    upload = next(i for i, step in enumerate(steps) if step.get("id") == "upload")
    assert verify < extract < upload
    assert "--sha $env:SOURCE_SHA" in scripts[verify]
    assert steps[verify]["env"]["SOURCE_SHA"] == "${{ inputs.source-sha }}"
    assert steps[extract]["env"]["NATIVE_SHA256"] == "${{ needs.native.outputs.sha256 }}"
    assert ".Hash -ne $env:NATIVE_SHA256" in scripts[extract]
    assert "$verified.root" in scripts[extract]
    assert "-WorkingDirectory $env:RUNNER_TEMP" in scripts[extract]
    assert "--self-test-report" in scripts[extract]
    assert "-Wait -PassThru" in scripts[extract] and "$process.ExitCode" in scripts[extract]
    assert "timeout-minutes" in steps[extract]


def test_required_gates_cover_all_jobs_and_share_opentui_checks() -> None:
    for name, title in (("ci", "CI"), ("opentui", "OpenTUI")):
        jobs = load_workflow(name + ".yml")["jobs"]
        gate = jobs.pop("required-gate")
        assert gate["name"] == f"{title} / Required Gate"
        assert gate["if"] == "always()"
        assert set(gate["needs"]) == set(jobs)
    for name, job in (("opentui", "runtime-smoke"), ("nightly", "opentui-matrix")):
        call = load_workflow(name + ".yml")["jobs"][job]
        assert call["uses"] == "./.github/workflows/_reusable-opentui.yml"
        assert call["with"]["os"] == "${{ matrix.os }}"
    ci = load_workflow("ci.yml")["jobs"]
    matrix = ci["python-versions"]["strategy"]["matrix"]
    assert matrix["python-version"] == ["3.10", "3.11", "3.12", "3.13"]
    python_test = load_workflow("_reusable-python.yml")["jobs"]["python-test"]
    assert "python -m pytest tests " in python_test["steps"][-1]["run"]
    assert python_test["steps"][0]["with"]["ref"] == "${{ inputs.source-sha || github.sha }}"
    for name in workflow_sources():
        for job in load_workflow(name)["jobs"].values():
            for step in job.get("steps", []):
                if step.get("uses", "").startswith("actions/checkout@"):
                    assert step["with"]["persist-credentials"] == "false"
