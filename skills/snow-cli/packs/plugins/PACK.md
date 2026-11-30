# Plugin & Store App Installation Pack (`snow-cli`)

Inspect installed/available ServiceNow plugins and Store apps, activate or install them via CI/CD REST (`sn_cicd`) or Global background scripts (`GlidePluginManagerWorker`), poll async progress, and troubleshoot activations.

Inspection, polling, and log queries use `snow-cli-ro`. Activation, installation, and rollback (`api post`, `script run`) require the full `snow-cli` binary. **Never activate, install, upgrade, or roll back without explicit user confirmation of target instance, plugin/app ID, version, and whether demo data should be loaded.**

## 1. Pre-flight checks (read-only — run first)

```bash
# 1. Confirm target instance, user, and build
snow-cli-ro auth status --verify

# 2. Check installed/known plugins and Store apps
snow-cli-ro scope list <search> --kind plugin --kind store-app

# 3. Check platform plugins in v_plugin (primary lookup; active is active|inactive|upgradable)
snow-cli-ro table list v_plugin \
  --query 'id=<plugin_id>' \
  --fields id,name,active,version,available_version,scope --limit 5

#    For a plugin family, use ID/scope prefixes (avoid loose idLIKEhr/nameLIKEhr)
snow-cli-ro table list v_plugin \
  --query 'idSTARTSWITHcom.sn_hr_^ORidSTARTSWITHsn_hr_^active=inactive' \
  --fields id,name,active,version,scope --limit 100

# 4. Optional: sys_plugins / sys_store_app / sys_upgrade_history_log often return ACL_DENIED (403);
#    if so, use v_plugin, sys_remote_app, `scope list`, or `GlidePluginManager.isActive(...)`
snow-cli-ro table list sys_plugins \
  --query 'source=<plugin_id>' \
  --fields source,name,active,version,install_date --limit 5

# 5. Check installed vs available Store / App Repo apps (sys_remote_app is the reliable pre-install catalog)
snow-cli-ro table list sys_store_app \
  --query 'scope=<scope>^ORnameLIKE<search>' \
  --fields sys_id,name,scope,version,latest_version,active,install_date --limit 20
snow-cli-ro table list sys_remote_app \
  --query 'scope=<scope>^ORnameLIKE<search>' \
  --fields sys_id,name,scope,latest_version --limit 20
snow-cli-ro table list sys_app_version \
  --query 'remote_application=<remote_app_sys_id>' \
  --fields sys_id,version,publish_date,dependencies \
  --order-by -publish_date --limit 10

# 6. Check CI/CD REST API (com.glide.continuousdelivery) properties
snow-cli-ro table list sys_properties \
  --query 'nameINsn_cicd.enabled,sn_cicd.plugin.activate.enabled,sn_cicd.plugin.rollback.enabled' \
  --fields name,value --limit 10
```

## 2. Activate plugins or install Store apps via CI/CD REST API (preferred — guarded write op)

Requires `admin` or `sn_cicd.sys_ci_automation` and `sn_cicd.enabled=true`. Runs asynchronously on the Application Operations Queue and returns `result.links.progress.id`. Pass `--data '{}'` for bodyless CI/CD POSTs.

```bash
# Activate a single platform plugin (no demo data)
snow-cli api post /api/sn_cicd/plugin/<plugin_id>/activate --data '{}'

# Install/upgrade a Store app (base_app_version for OOTB Store apps; version for custom apps)
snow-cli api post '/api/sn_cicd/app_repo/install?sys_id=<store_app_sys_id>&base_app_version=<version>' --data '{}'
snow-cli api post '/api/sn_cicd/app_repo/install?scope=<scope>&base_app_version=<version>' --data '{}'

# Batch install plugins and/or Store apps (required for load_demo_data: true via CI/CD)
# Plugins use plugin ID; Store apps use sys_remote_app.sys_id + requested_version
snow-cli api post /api/sn_cicd/app/batch/install \
  --data '{"name":"Plugin install","packages":[{"id":"<plugin_id>","type":"plugin","load_demo_data":false},{"id":"<store_app_sys_id>","type":"application","requested_version":"<version>","load_demo_data":false}]}'

# Roll back a plugin or batch (only when requested and a rollback context exists)
snow-cli api post /api/sn_cicd/plugin/<plugin_id>/rollback --data '{}'
snow-cli api post /api/sn_cicd/app/batch/rollback/<rollback_id> --data '{}'
```

## 3. Track async progress & verify completion (read-only)

Do not assume success when `POST` returns (`status: "0"` / Pending), or rely only on `v_plugin.active` while background work is still running.

```bash
# 1. Poll CI/CD progress until terminal ("0" Pending, "1" Running, "2" Successful, "3" Failed, "4" Canceled)
snow-cli-ro api poll /api/sn_cicd/progress/<progress_id> --preset cicd --interval-secs 10 --max-wait-secs 900
snow-cli-ro api get /api/sn_cicd/app/batch/results/<result_id>

#    Cross-check actual plugin activation state in v_plugin after batch completion
snow-cli-ro table list v_plugin \
  --query 'idIN<plugin_id_1>,<plugin_id_2>' \
  --fields id,name,active,version --limit 100

# 2. Execution Trackers (CI/CD, batch installs, GlideMultiPluginManagerWorker)
snow-cli-ro table list sys_execution_tracker \
  --query 'nameLIKE<plugin_id>' \
  --fields sys_id,name,state,percent_complete,message,detail_message,start_time,completion_time \
  --order-by -sys_created_on --display-value both --limit 10

# 3. Progress Workers (GlidePluginManagerWorker / plugin loads)
snow-cli-ro table list sys_progress_worker \
  --query 'nameLIKE<plugin_id>' \
  --fields sys_id,name,state,state_code,message,error_message,sys_updated_on \
  --order-by -sys_created_on --limit 10

# 4. Activation logs & skipped upgrade items (sys_upgrade_history_log may return ACL_DENIED; check in UI)
snow-cli-ro table list sys_plugin_log \
  --query 'plugin=<plugin_id>' \
  --fields sys_created_on,log,sys_created_by \
  --order-by -sys_created_on --limit 30
snow-cli-ro table list sys_upgrade_history_log \
  --query 'disposition=4^resolution_status=not_reviewed' \
  --fields file_name,target_name,type,disposition,resolution_status,sys_created_on \
  --order-by -sys_created_on --limit 30
```

## 4. Fallback via Global background script (when `sn_cicd` is unavailable — guarded write op)

Use only if `sn_cicd` returns 404/403 and the user approves a Global script. Add `w.setIncludeDemoData(true);` only if demo data was requested.

```bash
# Check activation status when v_plugin returns HTTP 500 (PDIs) and sys_plugins returns 403
snow-cli script run --scope global --code 'gs.info(GlidePluginManager.isActive("<plugin_id>"));'

# Activate a single plugin asynchronously (returns sys_progress_worker sys_id)
snow-cli script run --scope global --code 'var w = new GlidePluginManagerWorker(); w.setPluginId("<plugin_id>"); w.setProgressName("Activate <plugin_id>"); w.setBackground(true); w.start(); gs.info("progress_id=" + w.getProgressID());'

# Activate multiple plugins in one job (avoids lock contention; track in sys_execution_tracker)
snow-cli script run --scope global --code 'var w = new GlideMultiPluginManagerWorker(); w.setPluginIds(["<plugin_id_1>","<plugin_id_2>"]); w.setProgressName("Batch activate plugins"); w.setBackground(true); w.start();'
```

## 5. Gotchas

- **Irreversible & no demo data by default:** Platform plugins generally cannot be deactivated, and rollback requires a prior rollback context. Keep `load_demo_data: false` unless explicitly requested.
- **Store apps need `sys_id` in batch installs:** Passing the scope (e.g. `sn_vul`) as `id` fails with `"Application unavailable for installation on this instance"`. Look up `sys_remote_app` by `scope` and pass its `sys_id` (becomes `sys_scope.sys_id` once installed, then drops from `sys_remote_app`).
- **`app_repo/install` ignores demo data:** `app_repo/install?...&load_demo_data=true` still runs with `loadDemoData=false`. Use batch install for first installs; to load demo data into an already-installed Store app (same-version batch is a no-op), App Manager repair is `GET /api/sn_appclient/v1/appmanager/app/repair?app_id=<store_app_sys_id>&version=<version>&load_demo_data=true` (state-changing GET — confirm first; `snow-cli-ro api get` will not block it).
- **Large installs pause at ~8–10%:** Big Store dependency trees (e.g. VR pulling CMDB CI Class Models) can sit at "Enumerating customizations" for 30+ min holding `Update-Mutex` (`sys_mutex`, "CICD Operation") while queued jobs show "Pending resource locks". Check `sys_dictionary`/`sys_documentation` growth or tracker `percent_complete` before assuming a hang.
- **Entitlements, PDIs & upgrade windows:** Paid Store apps require entitlement/Store sync; on PDIs, many plugins must be activated from the Developer Portal and `v_plugin` often returns 500. CI/CD jobs pause during upgrade windows (default 2 h before upgrade); pending jobs (`state=0`) can be canceled in `sys_execution_tracker`.
- **Avoid parallel workers:** Use `/api/sn_cicd/app/batch/install` or `GlideMultiPluginManagerWorker` for multiple plugins to avoid lock contention.
- **Batch `Failed` at ~98% with transitive Store deps:** An unentitled transitive Store app (e.g. `sn_app_shn`) can fail the batch with `batch_items` still `Ready` even though every requested plugin activated. Verify requested IDs in `v_plugin` and inspect `batch/results/<result_id>` before retrying.
- **Verifying demo data:** Plugin XML loads bypass `sys_audit` and preserve original XML `sys_created_on` dates. Compare `table stats` before/after or query target domain tables and `sys_plugin_log` directly.
- **Load domain packs after install:** After activating a suite (HRSD, CSM, SecOps, CMDB, etc.), read its `packs/<domain>/PACK.md` before querying its tables.
