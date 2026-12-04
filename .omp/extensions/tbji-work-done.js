import { execFile } from 'node:child_process';
import { resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { promisify } from 'node:util';

const exec = promisify(execFile);
const pollIntervalMs = 250;
const playbackTimeoutMs = 20_000;

export default function tbjiWorkDone(pi) {
  if (process.platform !== 'win32' || !process.env.TBJI_EXE) return;

  const executable = resolve(process.env.TBJI_EXE);
  const profile = process.env.TBJI_SETTINGS ? ['--settings', resolve(process.env.TBJI_SETTINGS)] : [];
  let didWork = false;
  let latestRequest = 0;

  async function call(args, timeout = 4_000) {
    const { stdout } = await exec(executable, [...profile, ...args], { windowsHide: true, timeout });
    return JSON.parse(stdout);
  }

  function report(ctx, request, status) {
    pi.logger.info(`TB 姬工作完成 · ${status}`);
    if (request === latestRequest) ctx.ui.setStatus('tbji-work-done', `TB 姬 · ${status}`);
  }

  pi.on('tool_execution_end', (event, ctx) => {
    if (ctx.agent.kind === 'main' && !event.isError && !['todo', 'ask', 'wait'].includes(event.toolName)) {
      didWork = true;
    }
  });

  const reset = () => {
    didWork = false;
    latestRequest += 1;
  };
  pi.on('session_switch', reset);
  pi.on('session_clear', reset);
  pi.on('session_branch', reset);
  pi.on('session_tree', reset);

  pi.on('agent_end', async (event, ctx) => {
    if (ctx.agent.kind !== 'main' || event.willContinue || !didWork) return;

    // Consume the tool activity before the first await. A duplicate end event has no work to report.
    didWork = false;
    const last = event.messages.findLast(message => message.role === 'assistant');
    if (last?.stopReason !== 'stop') return;

    const request = ++latestRequest;
    try {
      const receipt = await call(['--action-event', 'work_done']);
      if (receipt.ok === false) {
        report(ctx, request, receipt.error);
        return;
      }
      if (receipt.state !== 'accepted' || !Number.isSafeInteger(receipt.requestId)) {
        throw new Error('无效的动作回执');
      }

      const id = receipt.requestId;
      const deadline = performance.now() + playbackTimeoutMs;
      let remaining;
      while ((remaining = Math.floor(deadline - performance.now())) > 0) {
        const status = await call(['--action-status', String(id)], Math.min(4_000, remaining));
        if (status.ok === false) {
          report(ctx, request, `#${id} ${status.error}`);
          return;
        }
        const { state, error } = status.playback;
        if (state !== 'accepted' && state !== 'playing') {
          if (!['ended', 'failed', 'cancelled'].includes(state)) throw new Error('无效的播放状态');
          report(ctx, request, `#${id} ${state}${error ? ` (${error})` : ''}`);
          return;
        }
        await delay(pollIntervalMs);
      }
      report(ctx, request, `#${id} playback_timeout`);
    } catch (error) {
      report(ctx, request, error.stderr?.trim() || error.message);
    }
  });
}
