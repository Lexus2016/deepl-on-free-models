const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

test('native relay accepts only own messages from the main website frame / Захищений обмін повідомленнями', async () => {
  let listener;
  const forwarded = [];
  const browser = {runtime: {
    id: 'our-extension',
    onMessage: {addListener: callback => listener = callback},
    sendNativeMessage: async (_app, payload) => { forwarded.push(payload); return {text: 'Hello'}; }
  }};
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../Web/background.js'), 'utf8'), {browser});
  const message = {type: 'native', payload: {operation: 'translate', text: 'Bonjour', target: 'uk'}};
  for (const sender of [
    {id: 'another-extension'},
    {id: 'our-extension', tab: {id: 1}, frameId: 1, url: 'https://example.test'},
    {id: 'our-extension', tab: {id: 1}, frameId: 0, url: 'file:///private/file.txt'}
  ]) assert.equal(listener(message, sender), undefined);
  assert.equal(forwarded.length, 0);
  const result = await listener(message, {id: 'our-extension', tab: {id: 1}, frameId: 0, url: 'https://example.test'});
  assert.equal(result.text, 'Hello');
  assert.deepEqual(forwarded, [message.payload]);
});
