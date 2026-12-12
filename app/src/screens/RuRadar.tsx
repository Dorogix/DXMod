import { useEffect, useRef, useState } from 'react';
import { api } from '../api';
import type { DownloadJob, RuCandidate, RuModRow, RuRadarReport } from '../api/contract';
import { RuInstallDialog } from '../components/ruRadar/RuInstallDialog';
import { RuNamesDialog } from '../components/ruRadar/RuNames';
import { RuRadarScreen } from '../components/ruRadar/RuRadarScreen';
import { useApp } from '../state/store';
import '../RuRadar.css';

const message = (failure: unknown) => (failure instanceof Error ? failure.message : String(failure));
/** Dynamic String Distributor on Nexus (stage D needs it in the build). */
const DSD_NEXUS_ID = 107676;

/** «Русификатор» (stages A–D): the core's report, its push events, the Nexus search, the translation install, «Русские названия» and the few writes it allows. */
export function RuRadarTab({ onShowMod, onRebuild, onSettings, onOpenInstaller }: { onShowMod: (name: string) => void; onRebuild: (tool: 'synthesis' | 'dyndolod' | 'eslifier') => void; onSettings: () => void; onOpenInstaller: (archive: string) => void }) {
  const { game, toolRunning, refreshMods } = useApp();
  const [report, setReport] = useState<RuRadarReport | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const autoScan = useRef(false);
  const [install, setInstall] = useState<{ row: RuModRow; candidate: RuCandidate } | null>(null);
  const [account, setAccount] = useState({ connected: false, premium: false });
  const [jobs, setJobs] = useState<DownloadJob[]>([]);
  const [namesOpen, setNamesOpen] = useState(false);
  const [namesBusy, setNamesBusy] = useState(false);

  // The install dialog needs the account (Premium downloads directly) and the live download queue.
  useEffect(() => {
    if (!install) return;
    let active = true;
    void api.getNexusAccount().then(a => { if (active) setAccount({ connected: a.connected, premium: a.isPremium }); }, () => {});
    void api.listDownloadJobs().then(list => { if (active) setJobs(list); }, () => {});
    const off = api.onDownloadJobs(list => { if (active) setJobs(list); });
    return () => { active = false; off(); };
  }, [install]);

  useEffect(() => {
    let active = true;
    const off = api.onRuRadar(next => {
      if (!active) return;
      setReport(next);
      setLoading(false);
      // The first visit of a profile: start the read-only scan once, without a click.
      if (!autoScan.current && next.scannedAt === null && !next.scanning && !next.notice) {
        autoScan.current = true;
        void api.scanRuRadar().catch(failure => { if (active) setError(message(failure)); });
      }
    });
    return () => { active = false; off(); };
  }, []);

  const gameBusy = game.state === 'running' || game.state === 'preparing';
  const writeBlocked = gameBusy ? 'игра запущена — закройте её' : toolRunning ? 'работает инструмент — дождитесь окончания' : null;
  const openDsdPage = () => { void api.openNexusPage(DSD_NEXUS_ID, false).catch(failure => setError(message(failure))); };
  const removeNames = () => {
    setNamesBusy(true);
    void api.removeRussianNames().then(next => { setReport(next); void refreshMods(); }, failure => setError(message(failure)))
      .finally(() => setNamesBusy(false));
  };

  return <>
  <RuRadarScreen
    report={report}
    loading={loading}
    error={error}
    writeBlocked={writeBlocked}
    onScan={() => { setError(null); void api.scanRuRadar().then(setReport, failure => setError(message(failure))); }}
    onHide={async (modIds, hidden) => { setReport(await api.setRuRadarHidden(modIds, hidden)); }}
    onShowMod={onShowMod}
    onPlanMenus={bases => api.planRussianMenus(bases)}
    onMakeMenus={async bases => { const result = await api.makeRussianMenus(bases); void refreshMods(); return result; }}
    onRemoveMenus={async bases => { setReport(await api.removeRussianMenus(bases)); void refreshMods(); }}
    onRebuild={onRebuild}
    onFindTranslations={async (modIds, refresh) => { setReport(await api.findTranslations(modIds, refresh)); }}
    onStopSearch={() => api.stopTranslationSearch()}
    onOpenNexusPage={nexusModId => { void api.openNexusPage(nexusModId, true).catch(failure => setError(message(failure))); }}
    onSettings={onSettings}
    onInstallTranslation={(row, candidate) => setInstall({ row, candidate })}
    onRemoveTranslation={async modName => { setReport(await api.removeTranslation(modName)); void refreshMods(); }}
    namesBusy={namesBusy}
    onOpenNames={() => setNamesOpen(true)}
    onRemoveNames={removeNames}
    onOpenDsdPage={openDsdPage}
  />
  {install && <RuInstallDialog
    row={install.row}
    candidate={install.candidate}
    account={account}
    jobs={jobs}
    onDownload={(nexusModId, fileId) => api.downloadNexusFile(nexusModId, fileId)}
    onOpenPage={nexusModId => { void api.openNexusPage(nexusModId, true).catch(failure => setError(message(failure))); }}
    onPickArchive={() => api.pickArchive()}
    onPlan={(archive, name, fomodSession) => api.planTranslationInstall(archive, install.row.modId, name ?? null, fomodSession ?? null)}
    onFomodStart={archive => api.fomodStart(archive)}
    onFomodNext={(session, selections) => api.fomodNext(session, selections)}
    onFomodBack={session => api.fomodBack(session)}
    onFomodCancel={session => api.fomodCancel(session)}
    onInstall={async req => { const result = await api.installTranslation(req); void refreshMods(); return result; }}
    onOpenInstaller={archive => { setInstall(null); onOpenInstaller(archive); }}
    onClose={() => setInstall(null)}
  />}
  {namesOpen && <RuNamesDialog
    initialExcluded={report?.names?.excluded ?? []}
    exists={Boolean(report?.names?.mod)}
    onPlan={excluded => api.planRussianNames(excluded)}
    onBuild={async excluded => { const result = await api.buildRussianNames(excluded); void refreshMods(); return result; }}
    onClose={() => setNamesOpen(false)}
    onOpenDsdPage={openDsdPage}
  />}
  </>;
}
