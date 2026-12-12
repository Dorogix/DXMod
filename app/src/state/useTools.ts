import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from '../api';
import type { ToolId, ToolInfo, ToolRunResult } from '../api/contract';
import { isMissingCommand } from '../api/preflightCompat';

/** Lives above the screen so running locks and results survive tab changes. */
export function useTools(scope: string | null, refreshMods: () => Promise<void>, toast: (text: string) => void) {
  const [tools, setTools] = useState<ToolInfo[] | null>(null);
  const [toolResults, setToolResults] = useState<Partial<Record<ToolId, ToolRunResult>>>({});
  const [toolResultAt, setToolResultAt] = useState<Partial<Record<ToolId, number>>>({});
  const [toolErrors, setToolErrors] = useState<Partial<Record<ToolId | 'dotnet', string>>>({});
  const [toolOperations, setToolOperations] = useState<Partial<Record<ToolId | 'dotnet', string>>>({});
  const [toolStarted, setToolStarted] = useState<Partial<Record<ToolId, number>>>({});
  const pending = useRef(new Set<string>());
  const localRun = useRef(false);
  const [runPending, setRunPending] = useState(false);
  const currentScope = useRef(scope);
  currentScope.current = scope;
  useEffect(() => {
    setTools(null); setToolResults({}); setToolResultAt({}); setToolErrors({}); setToolOperations({}); setToolStarted({});
    pending.current.clear();
    if (!scope) return;
    return api.onTools(rows => {
      if (scope !== currentScope.current) return;
      setTools(rows);
      setToolStarted(previous => Object.fromEntries(rows.filter(row => row.state === 'running')
        .map(row => [row.id, previous[row.id] ?? Date.now()])));
    });
  }, [scope]);
  const act = useCallback(async (id: ToolId | 'dotnet', kind: string, action: () => Promise<unknown>, missingMessage?: string) => {
    if (pending.current.has(id)) return;
    const startedIn = currentScope.current;
    pending.current.add(id);
    setToolOperations(previous => ({ ...previous, [id]: kind }));
    setToolErrors(previous => ({ ...previous, [id]: undefined }));
    try { await action(); }
    catch (error) {
      if (startedIn !== currentScope.current) return;
      if (isMissingCommand(error)) {
        if (missingMessage) setToolErrors(previous => ({ ...previous, [id]: missingMessage }));
        else {
          setTools([]);
          toast('Эта версия ядра ещё не поддерживает мастерскую. Доступны программы MO2.');
        }
      } else setToolErrors(previous => ({ ...previous, [id]: error instanceof Error ? error.message : String(error) }));
    } finally {
      if (startedIn === currentScope.current) {
        pending.current.delete(id);
        setToolOperations(previous => ({ ...previous, [id]: undefined }));
      }
    }
  }, [toast]);
  const runToolAction = useCallback((id: ToolId, kind: 'run' | 'prepare', action: () => Promise<ToolRunResult>, missingMessage?: string) => {
    if (localRun.current) return Promise.resolve();
    return act(id, kind, async () => {
      localRun.current = true; setRunPending(true);
      const startedIn = currentScope.current;
      setToolStarted(previous => ({ ...previous, [id]: Date.now() }));
      setToolResults(previous => ({ ...previous, [id]: undefined }));
      try {
        let result: ToolRunResult;
        try { result = await action(); }
        catch (error) {
          // A failed launch must not leave an optimistic running badge behind.
          try { const rows = await api.listTools(); if (startedIn === currentScope.current) setTools(rows); } catch { /* Keep the original error. */ }
          throw error;
        }
        if (startedIn !== currentScope.current) return;
        setToolResults(previous => ({ ...previous, [id]: result }));
        setToolResultAt(previous => ({ ...previous, [id]: Date.now() }));
        // Push normally supplies the final state; refresh also covers a lost terminal event.
        const rows = await api.listTools();
        if (startedIn !== currentScope.current) return;
        setTools(rows);
        await refreshMods();
      } finally { localRun.current = false; setRunPending(false); }
    }, missingMessage);
  }, [act, refreshMods]);
  const updateTool = useCallback((id: ToolId, action: () => Promise<ToolInfo>) => act(id, 'configure', async () => {
    const startedIn = currentScope.current;
    const next = await action();
    if (startedIn !== currentScope.current) return;
    setTools(previous => previous?.map(row => row.id === id ? next : row) ?? [next]);
    await refreshMods();
  }), [act, refreshMods]);
  const toolRunning = runPending || tools?.some(tool => tool.state === 'running') || Object.values(toolOperations).some(kind => kind === 'run' || kind === 'prepare');
  return { tools, toolResults, toolResultAt, toolErrors, toolOperations, toolStarted, toolRunning: !!toolRunning,
    runBuiltInTool: (id: ToolId) => runToolAction(id, 'run', () => api.runTool(id)),
    prepareSynthesisPatchers: () => runToolAction('synthesis', 'prepare', () => api.prepareSynthesis(),
      'Подготовка патчеров недоступна в этой версии ядра. Обновите ядро DXMod.'),
    installBuiltInTool: (id: ToolId) => act(id, 'install', () => api.installTool(id)),
    setToolOutput: (id: ToolId, mod: string | null) => updateTool(id, () => api.setToolOutputMod(id, mod)),
    setToolExe: (id: ToolId, path: string) => updateTool(id, () => api.setToolPath(id, path)),
    installSdk: () => act('dotnet', 'install', () => api.installDotnetSdk()),
  };
}
