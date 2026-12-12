use super::*;

/// A Crash Logger 1.27 log shaped like the owner's 13.11 crash (background actor load).
const ACTOR: &str = "CRASH TIME: 2026-11-13 22:12:29\r\n\
Skyrim SSE v1.6.1170\r\n\
CrashLoggerSSE v1-27-0-0 Oct 25 2026 06:20:14\r\n\
\r\n\
Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FF6F9FE789A SkyrimSE.exe+02B789A\tmov rcx, [rcx+0x130]\r\n\
Exception Flags: 0x00000000 (Continuable)\r\n\
Access Violation: Tried to read memory at 0x000000000130\r\n\
ACCESS VIOLATION ANALYSIS:\r\n\
\tInstruction: mov rcx, [rcx+0x130]\r\n\
\tBase Register: rcx = 0x0000000000000000 (likely invalid)\r\n\
\r\n\
POSSIBLE RELEVANT OBJECTS:\r\n\
\tRDI: (Character*) \"Кролик\" [0x0006E296] (\"Skyrim.esm\")\r\n\
\tRSP+60: (BSFadeNode*) \"skeleton.nif\"\r\n\
\tRSP+A0: (QueuedCharacter*)\r\n\
\tRSP+248: (BSFadeNode*) \"Campfire01Burning\" (\"dyndolod\\lod\\clutter\\campfire01landburning_dyndolod_lod.nif\")\r\n\
\tRSP+360: (TESObjectREFR*) [0xF20256D5] (\"DynDOLOD.esp\")\r\n\
\r\n\
PROCESS INFO:\r\n\
\tProcess Uptime: 00:25:58 (1558777ms)\r\n\
\r\n\
THREAD CONTEXT (HEURISTIC):\r\n\
\tLikely Role: Unknown (main or worker thread)\r\n\
\r\n\
CALL STACK ([P]robable / [S]tack scan):\r\n\
\t[ 0][P] 0x7FF6F9FE789A   SkyrimSE.exe+02B789A -> 18978+0x5A\tmov rcx, [rcx+0x130]\r\n\
\t[ 1][P] 0x7FF6F9ED0ACE   SkyrimSE.exe+01A0ACE -> 13355+0x1AE\tmov rcx, [0x00007FF6FBD63060]\r\n\
\t[ 2][P] 0x7FFD11C8DDA7   KERNEL32.DLL+002DDA7\r\n\
\t[ 3][S] 0x7FFC1EEA8AC3   ImprovedCameraSE.dll+0008AC3\txor edi, edi\r\n\
\t[ 4][S] 0x7FFD10EDC95B KERNELBASE.dll+00BC95B\r\n\
\r\n\
REGISTERS:\r\n\
\tRAX 0x6A               (size_t) [106]\r\n\
\tRCX 0x0                (size_t) [0]\r\n\
\tRDI 0x25CC8969600      (Character*) \"Кролик\" [0x0006E296] (\"Skyrim.esm\")\r\n\
\t\tFlags: 0x00020409 \r\n\
\t\tModified by: Skyrim.esm -> OCreatures.esp -> OneWithNature.esp -> SkyTEST Realistic Animals Lite - ESL.esp\r\n\
\t\tParentCell: ---\r\n\
\t\t\tFile: \"Occlusion.esp\"\r\n\
\t\t\tModified by: Skyrim.esm -> Update.esm -> Occlusion.esp\r\n\
\tR8  0x68               (size_t) [104]\r\n\
\r\n\
STACK:\r\n\
\t[RSP+0  ] 0x46               (size_t) [70]\r\n\
\t[RSP+48 ] 0x7FF6FA0156A7     (void* -> SkyrimSE.exe+02E56A7\tmov rbx, [rsp+0x48])\r\n\
\t[RSP+60 ] 0x25DC8A24280      (BSFadeNode*) \"skeleton.nif\"\r\n\
\t\tRTTIName: \"BSFadeNode\"\r\n\
\t[RSP+230] 0x16CB7CF3838      (char*) \"data\\MESHES\\actors\\rabbit\\rabbit.nif\"\r\n\
\r\n\
MODULES:\r\n\
\tXINPUT1_3.dll                                    0x000000400000\r\n\
\tImprovedCameraSE.dll                             0x7FFC1EE80000\r\n\
SKSE PLUGINS:\r\n\
\tImprovedCameraSE.dll v2.0.0.30\r\n\
\tYesImSure.dll v1.7\r\n\
\tActorLimitFix.dll\r\n\
\r\n\
GAME STATE:\r\n\
\tMain loop: active\r\n\
\r\n\
PLUGINS:\r\n\
\tLight: 3453\tRegular: 253\tTotal: 3706\r\n\
\t[ 0]     Skyrim.esm\r\n\
\t[ A]     ccbgssse067-daedinv.esm\r\n\
\t[F2]     DynDOLOD.esp\r\n\
\t[FE:D78] Boots Calves Fix.esp\r\n";

/// Shaped like the 14.11 save-time crash in SKSE with an overstressed VM.
const SAVE: &str = "CRASH TIME: 2026-11-14 00:07:22\n\
Skyrim SSE v1.6.1170\n\
CrashLoggerSSE v1-27-0-0 Oct 25 2026 06:20:14\n\
\n\
Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FFC759CD626 skse64_1_6_1170.dll+005D626\tmov r15, [rax+0x18]\n\
ACCESS VIOLATION ANALYSIS:\n\
\tBase Register: rax = 0x0000000000000006 (likely invalid)\n\
\n\
POSSIBLE RELEVANT OBJECTS:\n\
\tR12: (BSScript::Internal::VirtualMachine*)\n\
\tR13: (SKSEPersistentObjectStorage*)\n\
\tRSP+8: (FormID 0x14 -> PlayerCharacter* 0x3025E898100) \"Лунарис\" [0x00000014] (\"Apprentice.esp\")\n\
\tRSP+1A8: (SaveStorageWrapper*)\n\
\tRSP+6F0: (BGSSaveLoadManager*)\n\
\n\
CALL STACK ([P]robable / [S]tack scan):\n\
\t[ 0][P] 0x7FFC759CD626       skse64_1_6_1170.dll+005D626\n\
\t[ 1][P] 0x7FFC75989DA6       skse64_1_6_1170.dll+0019DA6\n\
\t[ 2][P] 0x7FF74E3CCE85              SkyrimSE.exe+09CCE85 -> 54041+0x395\ttest al, al\n\
\t[13][P] 0x7FFC46AF8AC3            OverlayFix.dll+0008AC3\txor edi, edi |  GetUserDataFixed\n\
\t[22][S] 0x7FFC207CA79B               wheeler.dll+001A79B\n\
\n\
REGISTERS:\n\
\tRAX 0x6                (size_t) [6]\n\
\tR12 0x2FEA223E100      (BSScript::Internal::VirtualMachine*)\n\
\t\tOverstressed: true\n\
\t\tFreeze State: kFrozen\n\
\t\tWaiting Function Messages: 12\n\
\t\tQueued Function Messages: \n\
[0] Type=kCall, Stack ID=248519, Stack State=kRunning, Object=\"Actor\", Function=\"IsInFaction\"\n\
... (9 more)\n\
\n\
\t\tRunning Stacks Count: 215\n\
\tR13 0x7FFC75A864D0     (SKSEPersistentObjectStorage*)\n\
\n\
STACK:\n\
\t[RSP+388 ] 0x2895E0F3F60      (BSScript::Internal::CodeTasklet*)\n\
\t\tStack Trace: \n\
[TMS_SFQ (FED0CD62)].TMS_StageFlowController.SetManualUpdate() - \"TMS_StageFlowController.psc\" Line 1288\n\
[TMS_SFQ (FED0CD62)].TMS_StageFlowController.OnUpdate() - \"TMS_StageFlowController.psc\" Line 2686\n\
\n\
\t[RSP+390 ] 0xC122EFEFD0       (void*)\n\
\n\
PLUGINS:\n\
\t[ 0]     Skyrim.esm\n\
\t[FE:D0C] TMS Stage Flow.esp\n";

#[test]
fn crash_logger_127_actor_load() {
    let log = parse(ACTOR);
    assert_eq!(log.format, LogFormat::CrashLogger);
    assert_eq!(log.crash_time.as_deref(), Some("2026-11-13 22:12:29"));
    assert_eq!(log.game_version.as_deref(), Some("1.6.1170"));
    assert_eq!(log.logger_version.as_deref(), Some("1-27-0-0"));
    assert_eq!(log.exception.as_deref(), Some("EXCEPTION_ACCESS_VIOLATION"));
    assert_eq!(log.module.as_deref(), Some("SkyrimSE.exe"));
    assert_eq!(log.offset.as_deref(), Some("02B789A"));
    assert_eq!(signature(&log), "SkyrimSE.exe+02B789A");
    let av = log.access.clone().unwrap();
    assert_eq!(av.kind.as_deref(), Some("read"));
    assert_eq!(av.base_register.as_deref(), Some("rcx"));
    assert_eq!(av.base_value, Some(0));
    assert_eq!(log.objects.len(), 5);
    assert_eq!(log.objects[0].location, "RDI");
    assert_eq!(log.objects[0].type_name, "Character*");
    assert_eq!(log.objects[0].name.as_deref(), Some("Кролик"));
    assert_eq!(log.objects[0].form_id, Some(0x0006E296));
    assert_eq!(log.objects[0].plugin.as_deref(), Some("Skyrim.esm"));
    assert_eq!(
        log.objects[3].path.as_deref(),
        Some(r"dyndolod\lod\clutter\campfire01landburning_dyndolod_lod.nif")
    );
    assert_eq!(log.frames.len(), 5);
    assert!(log.frames[0].probable && !log.frames[3].probable);
    assert_eq!(
        log.frames[3].module.as_deref(),
        Some("ImprovedCameraSE.dll")
    );
    assert_eq!(log.uptime_s, Some(25 * 60 + 58));
    assert_eq!(log.registers.len(), 4);
    let rdi = &log.registers[2];
    assert_eq!(rdi.location, "RDI");
    assert_eq!(rdi.details.len(), 5);
    assert_eq!(
        modified_by(rdi),
        [
            "Skyrim.esm",
            "OCreatures.esp",
            "OneWithNature.esp",
            "SkyTEST Realistic Animals Lite - ESL.esp"
        ],
        "the object's own chain, not the parent cell's"
    );
    assert_eq!(log.stack.len(), 4);
    assert_eq!(
        log.stack[1].points_into,
        Some(("SkyrimSE.exe".into(), "02E56A7".into()))
    );
    assert_eq!(log.modules, ["XINPUT1_3.dll", "ImprovedCameraSE.dll"]);
    assert_eq!(
        log.skse_plugins[0],
        ("ImprovedCameraSE.dll".into(), Some("2.0.0.30".into()))
    );
    assert_eq!(log.skse_plugins[2], ("ActorLimitFix.dll".into(), None));
    assert_eq!(log.game_state, ["Main loop: active"]);
    assert_eq!(log.plugins.len(), 4);
    assert_eq!(plugin_of_form(&log, 0xF20256D5), Some("DynDOLOD.esp"));
    assert_eq!(
        plugin_of_form(&log, 0xFED78001),
        Some("Boots Calves Fix.esp")
    );
    assert_eq!(
        plugin_of_form(&log, 0x0A000800),
        Some("ccbgssse067-daedinv.esm")
    );
    assert_eq!(plugin_of_form(&log, 0xFF000800), None);

    let cause = probable_cause(&log).unwrap();
    assert_eq!(
        cause,
        "Падение при фоновой подгрузке актёра «Кролик»: нулевой указатель (rcx = 0)"
    );
    let sus = suspects(&log);
    let find = |n: &str| {
        sus.iter()
            .find(|s| s.name == n)
            .unwrap_or_else(|| panic!("{n}: {sus:#?}"))
    };
    // The last edit of the actor is the strongest plugin; the base master is never a suspect.
    assert!(
        sus.iter()
            .all(|s| !s.name.eq_ignore_ascii_case("Skyrim.esm"))
    );
    let last = find("SkyTEST Realistic Animals Lite - ESL.esp");
    assert_eq!(last.kind, SuspectKind::Plugin);
    assert!(
        last.evidence.contains("последняя правка объекта «Кролик»"),
        "{}",
        last.evidence
    );
    assert!(last.weight > find("OCreatures.esp").weight);
    // Occlusion.esp edits the parent cell only: not the object's chain.
    assert!(sus.iter().all(|s| s.name != "Occlusion.esp"));
    // A DLL found only by the stack scan is a weak hint.
    let ic = find("ImprovedCameraSE.dll");
    assert!(
        ic.weight < 0.2 && ic.evidence.contains("слабая улика"),
        "{ic:?}"
    );
    assert_eq!(
        ic.lookup.as_deref(),
        Some(r"SKSE\Plugins\ImprovedCameraSE.dll")
    );
    let mesh = find(r"meshes\dyndolod\lod\clutter\campfire01landburning_dyndolod_lod.nif");
    assert_eq!(mesh.kind, SuspectKind::Mesh);
    let rabbit = find(r"meshes\actors\rabbit\rabbit.nif");
    assert_eq!(
        rabbit.lookup.as_deref(),
        Some(r"meshes\actors\rabbit\rabbit.nif")
    );
    // Sorted strongest first.
    assert!(sus.windows(2).all(|w| w[0].weight >= w[1].weight));
}

#[test]
fn skse_save_crash_with_overstressed_papyrus() {
    let log = parse(SAVE);
    assert_eq!(signature(&log), "skse64_1_6_1170.dll+005D626");
    let vm = log.vm.clone().unwrap();
    assert_eq!(vm.overstressed, Some(true));
    assert_eq!(vm.running_stacks, Some(215));
    assert_eq!(vm.waiting_messages, Some(12));
    assert_eq!(vm.frozen, Some(true));
    assert_eq!(log.script_frames.len(), 2);
    assert_eq!(log.script_frames[0].script, "TMS_StageFlowController");
    assert_eq!(
        log.script_frames[0].call,
        "TMS_StageFlowController.SetManualUpdate()"
    );
    assert_eq!(log.script_frames[0].line, Some(1288));
    assert_eq!(log.script_frames[0].form_id, Some(0xFED0CD62));
    assert_eq!(log.objects[2].type_name, "PlayerCharacter*");
    assert_eq!(log.objects[2].plugin.as_deref(), Some("Apprentice.esp"));
    assert_eq!(
        probable_cause(&log).unwrap(),
        "Перегрузка Papyrus при сохранении: SKSE упал, записывая ко-сейв, когда скриптовый \
         движок был перегружен (Overstressed, 215 работающих стеков)"
    );
    let sus = suspects(&log);
    let skse = sus
        .iter()
        .find(|s| s.name == "skse64_1_6_1170.dll")
        .unwrap();
    assert_eq!(skse.weight, 0.5, "repeated frames add nothing: {skse:?}");
    let script = sus
        .iter()
        .find(|s| s.name == "TMS_StageFlowController.pex")
        .unwrap();
    assert_eq!(script.kind, SuspectKind::Script);
    assert_eq!(
        script.lookup.as_deref(),
        Some(r"scripts\TMS_StageFlowController.pex")
    );
    assert!(
        sus.iter().any(|s| s.name == "TMS Stage Flow.esp"),
        "form id → light plugin"
    );
    let deep = sus.iter().find(|s| s.name == "OverlayFix.dll").unwrap();
    assert!(
        deep.weight <= 0.3,
        "deep probable frames are weak: {deep:?}"
    );
    // Without the overstressed VM it is only a save-time crash.
    let calm = SAVE.replace("Overstressed: true", "Overstressed: false");
    assert_eq!(
        probable_cause(&parse(&calm)).unwrap(),
        "Вылет при сохранении: SKSE упал, записывая данные скриптов в ко-сейв (.skse)"
    );
    // «Пульс Papyrus»: Overstressed with a frozen VM is flagged; not without either.
    assert!(analyze(SAVE).papyrus_overload);
    assert!(!analyze(&calm).papyrus_overload);
    assert!(!analyze(&SAVE.replace("kFrozen", "kNotFrozen")).papyrus_overload);
}

#[test]
fn older_layouts_other_rules_and_garbage() {
    // CrashLogger 1.9-style: no CRASH TIME, «PROBABLE CALL STACK:» without [P]/[S].
    let old = "Skyrim SSE v1.6.640\nCrashLoggerSSE v1-9-0-0 Apr 17 2023\n\n\
Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FF7DF6D5E36 hdtSMP64.dll+12345\n\n\
SYSTEM SPECS:\n\tOS: Windows 10\n\n\
PROBABLE CALL STACK:\n\t[0] 0x7FF7DF6D5E36 hdtSMP64.dll+0012345\n\t[1] 0x7FF7DF6D5E37 SkyrimSE.exe+0C35E36 -> 68854+0x116\n\n\
REGISTERS:\n\tRAX 0x0 (size_t) [0]\n\nSTACK:\n\t[RSP+0  ] 0x1 (size_t) [1]\n\n\
MODULES:\n\thdtSMP64.dll 0x0\n\nSKSE PLUGINS:\n\thdtSMP64.dll v1.50\n\nPLUGINS:\n\t[ 0]     Skyrim.esm\n";
    let log = parse(old);
    assert_eq!(log.format, LogFormat::CrashLogger);
    assert_eq!(log.crash_time, None);
    assert_eq!(
        signature(&log),
        "hdtSMP64.dll+0012345",
        "offset padded to 7"
    );
    assert!(log.frames.iter().all(|f| f.probable));
    assert_eq!(
        probable_cause(&log).unwrap(),
        "Ошибка доступа к памяти в плагине SKSE hdtSMP64.dll"
    );
    let sus = suspects(&log);
    assert_eq!(sus[0].name, "hdtSMP64.dll");
    assert!(sus[0].weight >= 0.9);

    // Outside every module: the first module frame names the group.
    let wild = "Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x01DB1251C640\n\
CALL STACK ([P]robable / [S]tack scan):\n\t[ 0][P] 0x01DB1251C640                            \n\
\t[ 1][S] 0x7FF73427AD8D                SkyrimSE.exe+014AD8D -> 11290+0xD\tcmp eax, 0x0A\n\
\t[ 3][S] 0x7FFD43978C19 TrueDirectionalMovement.dll+0028C19\tnop\n";
    let log = parse(wild);
    assert_eq!(signature(&log), "(вне модулей) ← SkyrimSE.exe+014AD8D");
    let cause = probable_cause(&log).unwrap();
    assert!(
        cause.starts_with("Переход по испорченному адресу"),
        "{cause}"
    );
    assert!(
        cause.contains("TrueDirectionalMovement.dll (слабая улика)"),
        "{cause}"
    );

    // C++ exception thrown by a plugin (KERNELBASE is only where it is raised).
    let cpp = "Unhandled exception \"C++ Exception\" at 0x7FFE516F483A KERNELBASE.dll+00C483A\tnop\n\
POSSIBLE RELEVANT OBJECTS:\n\tRSP+48: (boost::filesystem::filesystem_error*)\n\n\
CALL STACK ([P]robable / [S]tack scan):\n\t[ 0][P] 0x7FFE516F483A      KERNELBASE.dll+00C483A\n\
\t[ 1][P] 0x7FFD902ABF04   JContainers64.dll+018BF04\n\t[ 9][P] 0x7FFDBDE7F7B3 skse64_1_6_1170.dll+000F7B3\n";
    let log = parse(cpp);
    assert_eq!(
        probable_cause(&log).unwrap(),
        "Необработанное исключение C++ в JContainers64.dll: ошибка работы с файлами"
    );
    assert_eq!(suspects(&log)[0].name, "JContainers64.dll");

    // Mesh loader with the mesh path in the stack.
    let mesh = "Unhandled exception \"EXCEPTION_INT_DIVIDE_BY_ZERO\" at 0x7FF61E7D22D3 SkyrimSE.exe+0D422D3\tdiv [rbp+0xA0] |  NiSkinPartition::LoadBinary_D422D3)\n\
STACK:\n\t[RSP+230] 0x16CB7CF3838      (char*) \"data\\MESHES\\armor\\dragten\\ban\\1dr_ban_bandoliernslf_0.nif\"\n";
    let log = parse(mesh);
    assert_eq!(
        probable_cause(&log).unwrap(),
        "Повреждённый или несовместимый меш: сбой при загрузке (NiSkinPartition) файла \
         MESHES\\armor\\dragten\\ban\\1dr_ban_bandoliernslf_0.nif"
    );
    assert!(
        suspects(&log)
            .iter()
            .any(|s| s.name == r"meshes\armor\dragten\ban\1dr_ban_bandoliernslf_0.nif")
    );

    // Engine Fixes' allocator: memory damaged by someone else.
    let alloc = "Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FF840B0067F EngineFixes.dll+00F067F\txchg [rsi+0x10], eax |  src\\tbbmalloc\\frontend.cpp:2548 freeOwnObject\n";
    let log = parse(alloc);
    assert!(
        probable_cause(&log)
            .unwrap()
            .starts_with("Повреждение памяти")
    );
    let sus = suspects(&log);
    assert!(sus.iter().all(|x| x.weight <= 0.3), "{sus:?}");
    assert!(
        sus[0].evidence.contains("слабая улика"),
        "{}",
        sus[0].evidence
    );

    // Game code without a rule: honest «unknown».
    let plain = "Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FF6F9EA92B8 SkyrimSE.exe+01792B8\ttest [r8+r9*1], dl\n";
    assert_eq!(
        probable_cause(&parse(plain)).unwrap(),
        "Причина неизвестна: ошибка доступа к памяти в коде игры (SkyrimSE.exe+01792B8)"
    );

    // Garbage: no cause, no suspects, still a signature string.
    let a = analyze("hello\nworld");
    assert_eq!(a.format, LogFormat::Unknown);
    assert_eq!(a.probable_cause, None);
    assert!(a.suspects.is_empty());
    assert_eq!(a.signature, "(не разобран)");
}

#[test]
fn net_script_framework_log() {
    let nsf = "Unhandled native exception occurred at 0x7FF7A9D53E05 (SkyrimSE.exe+C53E05) on thread 3628!\n\n\
FrameworkName: NetScriptFramework\nFrameworkVersion: 10\nApplicationVersion: 1.5.97.0\nTime: 13 Jun 2020 00:16:28.032\n\n\
Possible relevant objects (2)\n{\n  [   1]    Character(FormId: 0001A694, File: `Skyrim.esm`, BaseForm: TESNPC(FormId: 0001A693, File: `Immersive Citizens.esp`))\n\
  [  18]    NiNode(Name: `NPC Root [Root]`)\n}\n\n\
Probable callstack\n{\n  [0]   0x7FF7A9D53E05     (SkyrimSE.exe+C53E05)          BSGeometry::unk_C53DF0+15\n\
  [1]   0x7FFB12345678     (hdtSMP64.dll+12345)             unk\n}\n\n\
Modules\n{\n  SkyrimSE.exe: 0x7FF7A9100000\n  hdtSMP64.dll: 0x7FFB12300000\n}\n";
    let log = parse(nsf);
    assert_eq!(log.format, LogFormat::NetScriptFramework);
    assert_eq!(signature(&log), "SkyrimSE.exe+0C53E05");
    assert_eq!(log.game_version.as_deref(), Some("1.5.97"));
    assert_eq!(log.frames.len(), 2);
    assert_eq!(log.frames[1].module.as_deref(), Some("hdtSMP64.dll"));
    assert_eq!(log.objects[0].type_name, "Character");
    assert_eq!(log.objects[0].form_id, Some(0x0001A694));
    assert_eq!(log.modules, ["SkyrimSE.exe", "hdtSMP64.dll"]);
    let sus = suspects(&log);
    assert!(sus.iter().any(|s| s.name == "hdtSMP64.dll"), "{sus:?}");
    assert!(
        sus.iter().any(|s| s.name == "Immersive Citizens.esp"),
        "{sus:?}"
    );
    assert!(probable_cause(&log).unwrap().contains("меш"), "BSGeometry");
}

/// `<user profile>\{OneDrive\Документы | Documents}\My Games\Skyrim Special Edition\<tail>`, built
/// from `USERPROFILE` at run time (no user name in the code); `None` when neither exists.
fn my_games_dir(tail: &[&str]) -> Option<std::path::PathBuf> {
    let home = std::path::PathBuf::from(std::env::var_os("USERPROFILE")?);
    [home.join("OneDrive").join("Документы"), home.join("Documents")]
        .into_iter()
        .map(|docs| tail.iter().fold(docs.join("My Games").join("Skyrim Special Edition"), |p, t| p.join(t)))
        .find(|p| p.is_dir())
}

/// Read-only run over the owner's real crash logs (`--ignored`): every log parses, with a
/// signature, a cause and suspects; prints the table for the report. Skipped without the folder.
#[test]
#[ignore]
fn real_crash_logs() {
    let Some(dir) = my_games_dir(&["SKSE"]) else {
        println!("no My Games SKSE folder under the user profile: skipped");
        return;
    };
    let dir = dir.as_path();
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("crash-") && n.ends_with(".log"))
        .collect();
    names.sort();
    assert!(names.len() >= 20, "{names:?}");
    for n in &names {
        let bytes = std::fs::read(dir.join(n)).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        let log = parse(&text);
        let a = analyze(&text);
        assert_eq!(a.format, LogFormat::CrashLogger, "{n}");
        assert!(log.exception.is_some(), "{n}");
        assert!(a.probable_cause.is_some(), "{n}");
        assert_ne!(a.signature, "(не разобран)", "{n}");
        let top: Vec<String> = a
            .suspects
            .iter()
            .take(4)
            .map(|s| format!("{} {:.2}", s.name, s.weight))
            .collect();
        println!(
            "{n}\t{}\t{}\t{}\t[{}]\tframes {} objects {} regs {} stack {} plugins {}",
            a.signature,
            a.exception.as_deref().unwrap_or("-"),
            a.probable_cause.as_deref().unwrap_or("-"),
            top.join("; "),
            log.frames.len(),
            log.objects.len(),
            log.registers.len(),
            log.stack.len(),
            log.plugins.len()
        );
    }
}
