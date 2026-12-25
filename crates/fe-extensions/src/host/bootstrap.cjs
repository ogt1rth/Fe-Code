'use strict';
// FE Code independent CommonJS compatibility pilot. No VS Code runtime code
// is redistributed here; behavior adapts the documented activation,
// commands.registerCommand and Disposable lifecycle contracts. This is a
// separate process for failure isolation, NOT a security sandbox.
const vm = require('node:vm');
const Module = require('node:module');
const path = require('node:path');
const { Console } = require('node:console');
const writeProtocol = process.stdout.write.bind(process.stdout);
globalThis.console = new Console({ stdout: process.stderr, stderr: process.stderr });

const VERSION = 1, MAX_FRAME = 256 * 1024, MAX_ENTRY = 128 * 1024;
const MAX_COMMANDS = 64, MAX_MESSAGES = 32, MAX_MESSAGE = 4096;
let session = null, sequence = 0, stage = 'new', busy = false, input = Buffer.alloc(0);
let extensionModule = null, context = null, declared = new Set(), registrations = new Map();
let messages = [], disposed = false;

function safeText(value) {
  if (typeof value !== 'string' || Buffer.byteLength(value, 'utf8') > MAX_MESSAGE ||
      /[\x00-\x08\x0b-\x1f\x7f-\x9f\u061c\u200e\u200f\u202a-\u202e\u2066-\u206f]/u.test(value)) throw new Error('Expected bounded literal string');
  return value;
}
function errorText(error) {
  let value;
  try { value = String(error?.message || error); } catch { value = 'Extension failed'; }
  value = value.replace(/[\x00-\x08\x0b-\x1f\x7f-\x9f\u061c\u200e\u200f\u202a-\u202e\u2066-\u206f]/gu,' ');
  while (Buffer.byteLength(value,'utf8') > MAX_MESSAGE) value = value.slice(0,Math.floor(value.length * 0.8));
  return value || 'Extension failed';
}
function commandId(id) {
  if (typeof id !== 'string' || !/^[A-Za-z0-9._-]{1,160}$/u.test(id) ||
      !declared.has(id)) throw new Error('Command not declared in the approved manifest');
  return id;
}
function registered() { return [...registrations.keys()].sort(); }
function pushMessage(value) {
  if (messages.length >= MAX_MESSAGES) throw new Error('Host message count limit exceeded');
  messages.push(safeText(value));
}
function takeMessages() { const result = messages; messages = []; return result; }

class Disposable {
  #call;
  constructor(call) {
    if (typeof call !== 'function') throw new TypeError('Disposable callback must be a function');
    this.#call = call;
  }
  dispose() {
    const call = this.#call;
    this.#call = undefined;
    if (call) call();
  }
  static from(...values) {
    return new Disposable(() => {
      let first;
      for (const disposable of values) {
        try { disposable.dispose(); } catch (error) { first ||= error; }
      }
      if (first) throw first;
    });
  }
}

const vscode = Object.freeze({
  Disposable,
  commands: Object.freeze({
    registerCommand(id, callback, thisArg) {
      if (stage !== 'activating' && stage !== 'active') throw new Error('Extension is not active');
      id = commandId(id);
      if (typeof callback !== 'function' || registrations.has(id)) throw new Error('Invalid or duplicate command registration');
      const item = { callback, thisArg };
      registrations.set(id,item);
      return new Disposable(() => { if (registrations.get(id) === item) registrations.delete(id); });
    },
    async executeCommand(id, ...args) {
      id = commandId(id);
      const entry = registrations.get(id);
      if (!entry) throw new Error('Command is not registered');
      // This is extension-local dispatch only. No command is forwarded to the
      // Rust/native workbench; no user text, URI or OS service is exposed.
      return await entry.callback.apply(entry.thisArg,args);
    }
  }),
  window: Object.freeze({
    async showInformationMessage(message, ...args) {
      if (args.length) throw new Error('Message action items are not supported');
      pushMessage(message);
      return undefined;
    }
  })
});

function compatibilityRequire(name) {
  if (name === 'vscode') return vscode;
  throw new Error('Only self-contained CommonJS and require("vscode") are supported');
}
function primitive(value) {
  if (value === undefined || value === null) return null;
  if (typeof value === 'string') return safeText(value);
  if (typeof value === 'boolean' || (typeof value === 'number' && Number.isFinite(value))) return value;
  throw new Error('Command result must be a bounded literal primitive');
}

async function disposeExtension() {
  if (disposed) return 0;
  disposed = true;
  let count = 0;
  let failure;
  try {
    if (typeof extensionModule?.deactivate === 'function') await extensionModule.deactivate();
  } catch (error) { failure=error; }
  try {
    if (context && Array.isArray(context.subscriptions)) {
      if (context.subscriptions.length > MAX_COMMANDS) throw new Error('Subscription count exceeds limit');
      for (const item of context.subscriptions) {
        if (typeof item?.dispose !== 'function') continue;
        try { item.dispose(); count++; } catch (error) { failure ||= error; }
      }
      context.subscriptions.length = 0;
    }
  } catch (error) { failure ||= error; }
  registrations.clear();
  if (failure) throw failure;
  return count;
}

function frame(value) {
  const data=Buffer.from(JSON.stringify(value),'utf8');
  if (!data.length || data.length>MAX_FRAME) throw new Error('Protocol reply too large');
  const head=Buffer.allocUnsafe(4);
  head.writeUInt32BE(data.length,0);
  writeProtocol(Buffer.concat([head,data]));
}
function reply(request,ok,payload) { frame({version:VERSION,session,id:request.id,ok,payload}); }
function validateRequest(r) {
  if (!r || Object.keys(r).length!==5 || r.version!==VERSION ||
      typeof r.session!=='string' || !/^[1-9][0-9]{0,19}$/u.test(r.session) ||
      !Number.isInteger(r.id) || r.id!==sequence+1 || r.id>0xffffffff ||
      typeof r.payload!=='object' || r.payload===null || Array.isArray(r.payload)) throw new Error('Invalid protocol request');
  if (session===null && r.op==='hello') session=r.session;
  if (session!==r.session) throw new Error('Wrong protocol session');
  sequence=r.id;
}
async function operation(r) {
  validateRequest(r);
  messages=[];
  switch (r.op) {
    case 'hello':
      if (stage!=='new' || Object.keys(r.payload).length) throw new Error('Invalid handshake');
      stage='ready';
      reply(r,true,{runtime: 'node', protocol:VERSION});
      return;
    case 'activate':
      if (stage!=='ready' || Object.keys(r.payload).length!==3) throw new Error('Invalid activation');
      try {
        const {source,filename,commands}=r.payload;
        if (typeof source!=='string'||Buffer.byteLength(source,'utf8')>MAX_ENTRY ||
            typeof filename!=='string'||!filename.length||Buffer.byteLength(filename,'utf8')>4096 ||
            !Array.isArray(commands)||commands.length>MAX_COMMANDS ||
            commands.some(id=>typeof id!=='string'||!/^[A-Za-z0-9._-]{1,160}$/u.test(id)) ||
            new Set(commands).size!==commands.length) throw new Error('Invalid approved activation snapshot');
        declared=new Set(commands);
        stage='activating';
        // Execute captured reviewed bytes, not a mutable entry on disk.
        // This deliberately supports a self-contained CJS subset only.
        const wrapper=vm.runInThisContext(Module.wrap(source),{filename,displayErrors:true});
        const moduleObject={exports:{}};
        wrapper.call(moduleObject.exports,moduleObject.exports,compatibilityRequire,moduleObject,filename,path.dirname(filename));
        extensionModule=moduleObject.exports;
        context={subscriptions:[]};
        if (typeof extensionModule?.activate==='function') await extensionModule.activate(context);
        if (context.subscriptions.length>MAX_COMMANDS) throw new Error('Subscription count exceeds limit');
        stage='active';
        reply(r,true,{registered:registered(),messages:takeMessages()});
      } catch (error) {
        try { await disposeExtension(); } catch {}
        stage='faulted';
        reply(r,false,{error:errorText(error)});
      }
      return;
    case 'execute':
      if(stage!=='active'||Object.keys(r.payload).length!==1)throw new Error('Invalid command request');
      try {
        const value=primitive(await vscode.commands.executeCommand(r.payload.command));
        reply(r,true,{registered:registered(),messages:takeMessages(),value});
      } catch(error) {
        reply(r,false,{registered:registered(),messages:takeMessages(),error:errorText(error)});
      }
      return;
    case 'deactivate':
      if(stage!=='active'||Object.keys(r.payload).length)throw new Error('Invalid deactivation');
      stage='stopping';
      try {
        const count=await disposeExtension();
        stage='closed';
        reply(r,true,{disposed:count,messages:takeMessages()});
      } catch(error) {
        stage='faulted';
        reply(r,false,{error:errorText(error)});
      }
      return;
    default: throw new Error('Unsupported operation');
  }
}
function protocolFailure(error) {
  process.stderr.write('FE extension protocol error: '+errorText(error)+'\n');
  process.exitCode=1;
  process.stdin.destroy();
}
function ingest(chunk) {
  if(busy || input.length+chunk.length>MAX_FRAME+4){protocolFailure(new Error('Unexpected concurrent or oversized frame'));return;}
  input=Buffer.concat([input,chunk]);
  if(input.length<4)return;
  const length=input.readUInt32BE(0);
  if(!length||length>MAX_FRAME){protocolFailure(new Error('Invalid frame length'));return;}
  if(input.length<length+4)return;
  if(input.length!==length+4){protocolFailure(new Error('More than one operation in flight'));return;}
  const data=input.subarray(4);
  input=Buffer.alloc(0);
  busy=true;
  Promise.resolve().then(()=>operation(JSON.parse(data.toString('utf8'))))
    .catch(protocolFailure).finally(()=>{busy=false;});
}
process.stdin.on('data',ingest);
process.stdin.on('end',()=>{if(input.length||busy)protocolFailure(new Error('Incomplete host operation'));});
process.stdin.on('error',protocolFailure);
