import { fetchFunction } from './helpers.js';
import { buildURL, GOOG_API_KEY } from 'bgutils-js/utils';
import { BotGuardClient, parseChallengeData } from 'bgutils-js/botguard';
import type { WebPoSignalOutput } from 'bgutils-js/shared-types';
import { WebPoMinter, createColdStartToken } from 'bgutils-js/webpo';

const WAA_REQUEST_KEY = 'O43z0dpjhgX20SCx4KAo';

export class BotguardService {
  private queue: Promise<unknown> = Promise.resolve();

  public mintColdStartToken(contentBinding: string) {
    return createColdStartToken(contentBinding);
  }

  /** Mint a WebPo token bound to `contentBinding` from a fresh BotGuard challenge. */
  public mintWebPoToken(contentBinding: string): Promise<string> {
    const run = this.queue.then(
      () => this.mintOnce(contentBinding),
      () => this.mintOnce(contentBinding),
    );
    this.queue = run.catch(() => {});
    return run;
  }

  private async mintOnce(contentBinding: string): Promise<string> {
    // The jnn-pa endpoint (not YouTube's /api/jnn/v1) registers the WebPo minter in WebKitGTK.
    const challengeResponse = await fetchFunction(buildURL('Create', false), {
      method: 'POST',
      headers: {
        'content-type': 'application/json+protobuf',
        'x-goog-api-key': GOOG_API_KEY,
        'x-user-agent': 'grpc-web-javascript/0.1',
      },
      body: JSON.stringify([WAA_REQUEST_KEY]),
    });
    if (!challengeResponse.ok) throw new Error(`BotGuard Create HTTP ${challengeResponse.status}`);
    const challenge = parseChallengeData(await challengeResponse.json());
    if (!challenge?.program || !challenge.globalName) throw new Error('no BotGuard challenge');
    const interpreter = challenge.interpreterJavascript?.privateDoNotAccessOrElseSafeScriptWrappedValue;
    if (!interpreter) throw new Error('no BotGuard interpreter');
    new Function(interpreter)();

    const client = await BotGuardClient.create({
      globalObject: globalThis,
      globalName: challenge.globalName,
      program: challenge.program,
    });
    try {
      const webPoSignalOutput: WebPoSignalOutput = [];
      const botguardResponse = await client.snapshot({ webPoSignalOutput }, 10_000);
      if (!botguardResponse) throw new Error('empty BotGuard snapshot');
      const res = await fetchFunction(buildURL('GenerateIT', false), {
        method: 'POST',
        headers: {
          'content-type': 'application/json+protobuf',
          'x-goog-api-key': GOOG_API_KEY,
          'x-user-agent': 'grpc-web-javascript/0.1',
        },
        body: JSON.stringify([WAA_REQUEST_KEY, botguardResponse]),
      });
      if (!res.ok) throw new Error(`GenerateIT HTTP ${res.status}`);
      const data = await res.json();
      const integrityToken = Array.isArray(data) && typeof data[0] === 'string' ? data[0] : undefined;
      if (!integrityToken) {
        throw new Error(`GenerateIT returned no integrity token (signals=${webPoSignalOutput.length})`);
      }
      const minter = await WebPoMinter.create({ integrityToken }, webPoSignalOutput);
      return await minter.mintAsWebsafeString(contentBinding);
    } finally {
      try {
        await client.shutdown();
      } catch {}
    }
  }
}

export const botguardService = new BotguardService();
