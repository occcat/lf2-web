'use strict';

// `span` is how far the numbers of fighters are moved for each guest, the other editions whose fighters play along.
// `exchange` gets files from others in the room, see createExchange().
window.installOnline = ({game, manifest, canvas, escapeText: esc, beforeOpen, gather, span, exchange}) => {
  const byId = id => document.getElementById(id);
  const toggle = byId('onlineToggle');
  const modal = byId('onlineModal');
  const main = byId('netMain');
  const ping = byId('netPing');
  const message = byId('netNotice');
  const editions = {ver1: '凯特 · 经典', ver2: '凯特 · Plus', ver3: '凯特 · 2xPlus', ntsd: '火影 NTSD', vanilla: 'LF2 原版'};
  const modes = ['自由对战', '合作闯关', '生存挑战'];
  const teams = ['', '红队', '蓝队', '绿队', '黄队'];
  // What the fighters of a versus match can start with. A service older than the choice names none.
  const health = {500: '500', 1000: '1000', 2000: '2000', 5000: '5000'};
  // About how many megabytes each edition has, and what it needs as a guest.
  const weights = {vanilla: 12, ver1: 21, ver2: 25, ver3: 27, ntsd: 30,
    'guest:vanilla': 9, 'guest:ver1': 14, 'guest:ver2': 14, 'guest:ver3': 14, 'guest:ntsd': 21};
  const address = location.protocol === 'https:' ? 'wss://' + location.host + '/ws' : 'ws://127.0.0.1:18766/ws';
  const read = (key, fallback) => {
    try { return sessionStorage.getItem('lf2.net.' + key) || fallback; } catch { return fallback; }
  };
  const store = (key, value) => {
    try { sessionStorage.setItem('lf2.net.' + key, value); } catch {}
  };
  let server = read('server', address);
  let name = read('name', '玩家' + Math.floor(100 + Math.random() * 900));
  let code = '';
  // Whether the datagrams of a rollback match may take the direct way as well, and files, see direct.js. The others learn the
  // address of this computer, so who does not want that is not asked again.
  let direct = true;
  try { direct = localStorage.getItem('lf2_net_direct') !== 'off'; } catch {}
  // Whether others in the room may get from here what their sites do not have, and for what this player has agreed to get
  // files from others.
  let sharing = true, agreed = [];
  try {
    sharing = localStorage.getItem('lf2_net_share') !== 'off';
    agreed = localStorage.getItem('lf2_net_fetch')?.split(',') ?? [];
  } catch {}
  let room, catalog, fighters, socket, resume, retry, heartbeat;
  let guests = []; // Of the room, and of the engine as long as there is a room.
  let busy = false, lastMessage = 0, deadline = 0, leaving = null;
  // Why this page leaves a room by itself, and why it has given up a match. What the relay says after that is less clear.
  let farewell, broken;
  // `over`: the engine has the result and stays at that frame. `finished`: nothing more is sent or played. A match with
  // `match.rollback` is played by Module.rollback, which counts the frames itself. All others are in lockstep.
  let match = null, frame = 0, over = false, finished = false;
  let clock; // See wind().
  // A rollback match goes on while the line to the relay is broken: `adrift` until this page is back in the room. What the
  // relay has to know about the match may then be lost, so the last of it is `told` again. `gone` has the seats of others
  // whose line is broken, and until when the relay waits for them.
  let adrift = false, told = null, links = null, stun;
  let near = null; // The direct ways for files, see lookNear().
  const gone = new Map();
  // What the room is about: its edition, guests and build, see load(). The site may not have all of it: `lent` names what
  // comes from others then, in the words of share.js. Until the engine can load it, this player has a seat and nothing
  // else, and `fetching` says how far that is. `asking` is before the player has agreed to it. It is the same while other
  // guests are loaded, see follow() and invite(). Only the latest of these goes on: what it awaits may be out of date.
  let target = {}, lent = [], fetching = null, asking = null;
  let opened = null; // What the relay can do about files, see createExchange().
  let build = '', settled = true; // What this page has loaded, and whether the relay has heard of it if that took a while.
  let chosen = true; // Whether this player has a fighter that exists.
  // What was played before the room, to go back to if what others gave is not complete. That takes a while, and the page
  // is `astray` until then.
  let before = null, returning = Promise.resolve(), astray = false;
  let draft = {}, pings = 0, pongs = 0;
  // What the relay knows: from 2 on it does not wait for the comparison of the states, so that frames can be played
  // later than they arrive, and it finds an input delay by itself from the round trips that the players report. From 3
  // on it can run a match with rollback, in which everybody plays on without waiting for the input of the others. From 4
  // on a room can have guests. From 5 on a rollback match outlives a broken line, and it helps pages to find a direct way.
  let rev = 0;
  let trips = [], reported = []; // The last round trips of this computer, and what each seat reported.
  let lineup = '', percent = null, eager = false; // See collect().
  let redraw; // See render().
  const now = () => Math.floor(performance.now()) >>> 0;
  // Half of the round trips take no longer than the first number, and 19 of 20 no longer than the second.
  function spread() {
    const sorted = [...trips].sort((a, b) => a - b);
    return [.5, .95].map(part => sorted[Math.ceil(part * sorted.length) - 1]);
  }
  function notice(text = '', error = false) {
    message.dataset.error = String(error);
    message.textContent = text;
  }
  function lock(active) {
    for (const node of document.querySelectorAll('#familyPills,#modePills,#quickActionGroup,#functionGrid button:nth-child(-n+9),#btnUnlock,#btnRefillMp,#btnInterlink')) {
      node.inert = active;
      node.classList.toggle('net-locked', active);
    }
    toggle.classList.toggle('in-room', !!room);
    label();
  }
  // The button is what the player sees of the room during a match.
  function label() {
    const left = until => Math.max(0, Math.ceil((until - Date.now()) / 1000));
    const away = [...gone.keys()].sort().map(seat => 'P' + (seat + 1)).join('、');
    toggle.classList.toggle('waiting', adrift || !!away);
    toggle.querySelector('span').textContent = adrift ? `重连中 · ${left(deadline)} 秒`
      : away ? `${away} 掉线 · ${left(Math.min(...gone.values()))} 秒` : room ? '房间 ' + room.code : '联机';
  }
  const clearInput = () => {
    if (match) match.rollback ? Module.rollback.clearInput() : Module._lf2_web_online_clear_input();
  };
  function show() {
    if (modal.open) return;
    beforeOpen();
    clearInput();
    modal.showModal();
  }
  function hide() {
    modal.close();
    clearInput();
    canvas.focus();
  }
  const listed = (choices, value) => Object.entries(choices).map(([key, text]) =>
    `<option value="${esc(key)}" ${String(value) === key ? 'selected' : ''}>${esc(text)}</option>`).join('');
  function select(id, title, choices, value, disabled = false, options = listed(choices, value)) {
    return `<select id="net-${id}" aria-label="${title}" ${disabled ? 'disabled' : ''}>${options}</select>`;
  }
  // The fighters to choose from. With guests, those of each edition are under its name.
  function cast(id, title, value) {
    if (!guests.length) return select(id, title, fighters, value);
    const groups = [room.edition, ...guests].map((edition, n) => {
      const own = Object.entries(fighters).filter(([id]) => Math.floor(id / span) === n);
      return `<optgroup label="${esc(editions[edition])}">${listed(Object.fromEntries(own), value)}</optgroup>`;
    });
    return select(id, title, fighters, value, false, groups.join(''));
  }
  // Here and in the engine a fighter is one number, see docs/loading.md. The relay gets the number that the fighter has in
  // the edition it comes from, and the name of that edition if it is a guest.
  const homeward = seat => ({...seat, fighter: seat.fighter % span,
    ...(seat.fighter >= span && {home: guests[Math.floor(seat.fighter / span) - 1]})});
  const inward = ({home, ...seat}) => ({...seat, fighter: seat.fighter + span * (guests.indexOf(home) + 1)});
  const same = (some = [], others = []) => some.join() === others.join();
  const titles = sets => sets.map(of => of.startsWith('guest:') ? editions[of.slice(6)] + ' 的角色' : editions[of]).join('、');
  const heading = state => [target.edition, ...guests].map(key => editions[key]).join(' ＋ ') + ' · ' + state;
  const megabytes = bytes => (bytes / 1e6).toFixed(1);
  // How long so many bytes from others will take, if that is known.
  function wait(bytes) {
    const seconds = bytes / exchange.speed();
    return !Number.isFinite(seconds) ? '' : seconds < 55 ? `，大约还要 ${5 * Math.ceil(seconds / 5)} 秒` : `，大约还要 ${Math.ceil(seconds / 60)} 分钟`;
  }
  const holders = of => room.players.filter(({share}, seat) => seat !== room.slot && window.lends(share, of))
    .map(({id, connected}) => ({id, away: !connected, ...(near?.isOpen(id) && {ask: (...request) => near.ask(id, ...request)})}));
  // Files come straight from the others where there is a way, as long as nobody plays. Called whenever somebody comes or
  // goes, or something else is needed.
  function lookNear() {
    const {id, rtc} = room?.players[room.slot] ?? {};
    if (room?.phase !== 'lobby' || rev < 6 || !rtc || id === undefined) {
      near?.close();
      near = null;
      return;
    }
    near ??= window.openNear({
      RTCPeerConnection: window.RTCPeerConnection, stun: stunAddress(), answer: exchange.answer, gives: () => exchange.share().length > 0,
      signal: (to, data) => send({type: 'signal', to, data}),
    });
    const able = room.players.filter(player => player.rtc === rtc && player.id !== undefined && player.id !== id).map(player => player.id);
    const sets = fetching ? fetching.sets : lent.filter(of => !exchange.isComplete(of));
    const have = new Set(sets.flatMap(of => holders(of).map(({id}) => id)));
    near.meet(able, able.filter(id => have.has(id)));
  }
  const stunAddress = () => Number.isInteger(stun) && `stun:${new URL(server).hostname}:${stun}`;
  function home() {
    byId('netTitle').textContent = '联机游戏';
    // Without all files of an edition there cannot be a room of one's own.
    const here = Object.fromEntries(Object.entries(editions).filter(([key]) => !game.lacksFiles(key)));
    main.innerHTML = `<div class="fields">
      <label>昵称<input id="netName" maxlength="16" autocomplete="off" value="${esc(name)}"></label>
      <label>创建房间的版本${select('edition', '游戏版本', here, game.getEdition())}</label>
      <label class="check"><input id="netGuests" type="checkbox"><span id="netGuestsLabel"></span></label>
    </div>
    <button class="primary" id="netCreate">创建房间</button>
    <div class="divider-text">或加入已有房间</div>
    <div class="join">
      <input id="netCode" class="code" aria-label="房间号" placeholder="6 位房间号" inputmode="numeric" maxlength="6" value="${esc(code)}">
      <button id="netJoin">加入房间</button>
    </div>
    <small>支持 2–4 人对战、合作闯关和生存挑战。加入时自动切换到房间的版本，带不带别的版本的角色也跟着房间。双方需使用同一服务和相同的游戏数据。</small>
    <details><summary>联机服务</summary>
      <input id="netServer" aria-label="联机服务地址" spellcheck="false" value="${esc(server)}">
      <label class="check"><input id="netDirect" type="checkbox"><span>尽量直连</span></label>
      <small>回滚对局中同时与队友、对手的网页直接收发，延迟通常更低。在准备区里取和给文件也直接传，快得多。他们能看到你的网络地址。关掉后只经过联机服务。</small>
      <label class="check"><input id="netShare" type="checkbox"><span>把游戏文件传给缺少的人</span></label>
      <small>房间里有人的网站没有这个版本时，由你的网页传给他。会占用你的上传带宽，最多约 30 MB。</small>
    </details>`;
    byId('netShare').checked = sharing;
    byId('netShare').onchange = ({target}) => {
      sharing = target.checked;
      try { localStorage.setItem('lf2_net_share', sharing ? 'on' : 'off'); } catch {}
    };
    byId('netDirect').checked = direct;
    byId('netDirect').onchange = ({target}) => {
      direct = target.checked;
      try { localStorage.setItem('lf2_net_direct', direct ? 'on' : 'off'); } catch {}
    };
    // As the switch of the page says, until the player says something else. Not every edition can have guests.
    const edition = byId('net-edition'), along = byId('netGuests');
    let wish = game.getGuests().length > 0;
    along.onchange = () => { wish = along.checked; };
    edition.onchange = () => {
      const others = game.guestsFor(edition.value);
      along.disabled = !others.length || others.some(key => game.lacksFiles('guest:' + key));
      along.checked = wish && !along.disabled;
      byId('netGuestsLabel').textContent = '带上' + (game.guestLabel(edition.value) ?? '别的版本的角色');
    };
    edition.onchange();
    byId('netCreate').onclick = () => enter('create');
    byId('netJoin').onclick = () => enter('join');
  }
  // The relay takes the rules as a whole, and a fighter together with a team. Until it has answered, whatever this player
  // has changed goes before what the room says, so that the next change does not undo the last one. It answers in order:
  // the pong for a ping sent after a change comes when the change is done with.
  function change(type, value) {
    draft[type] = value;
    send({type, ...(type === 'config' ? {config: {...value, bots: value.bots.map(homeward)}} : homeward(value))});
    beat();
    draft.until = pings;
    eager = false;
    collect();
    showReady();
  }
  function beat() {
    pings++;
    send({type:'ping', time:now(), ...(trips.length && {rtt: Math.min(spread()[1], 9999)})});
  }
  function showTrips() {
    const [middle, most] = spread();
    ping.textContent = !trips.length ? '' : (middle === most ? most : middle + '–' + most) + ' ms' +
      (match?.rollback && modal.open ? ` · 回滚 ${Module.rollback.stats().rollbackDepth} 帧` : '');
    // Only the texts: drawing the room anew would close a list of choices that is open.
    for (let i = 0; i < 4; i++) {
      const place = byId('netTrip' + i);
      if (place) place.textContent = Number.isInteger(reported[i]) ? reported[i] + ' ms' : '';
      const way = byId('netWay' + i), short = links?.isOpen(i);
      if (!way) continue;
      way.textContent = short ? '直连' : '中继';
      way.className = short ? 'ready' : '';
    }
  }
  const view = () => ({...room, config: draft.config ?? structuredClone(room.config),
    players: room.players.map((player, i) => i === room.slot ? {...player, ...draft.select} : player)});
  // A match online never waits for files, so everybody gets them in the room: those of all fighters, and of the arena or
  // of the first enemies. `percent` tells how far that is, or is null when all are here. Until then this player cannot be
  // ready. One who is `eager` has asked to be, and will be as soon as the files are here.
  function collect() {
    const {players, config: {mode, map, bots}} = view();
    // Who is still getting files has not chosen yet.
    const ids = [...new Set([...players.filter(({stale}) => !stale), ...bots].map(seat => seat.fighter))];
    const wanted = [mode ? 'stage' : 'map', map, ...ids].join();
    if (wanted === lineup) return;
    lineup = wanted;
    percent = null;
    gather(ids, mode ? -1 : map, mode ? map : -1, (done, total) => {
      if (lineup !== wanted) return;
      percent = Math.floor(100 * done.bytes / total.bytes);
      showReady();
    }).then(() => {
      if (lineup !== wanted) return;
      percent = null;
      if (eager) send({type: 'ready', ready: true});
      eager = false;
      showReady();
    });
  }
  function showReady() {
    const button = byId('netReady');
    if (!button) return;
    const {ready} = view().players[room.slot];
    button.textContent = ready ? '取消准备' : percent === null ? '准备' : eager ? `正在下载 ${percent}%` : `准备（已下载 ${percent}%）`;
    button.className = ready || eager ? '' : 'primary';
  }
  const maps = mode => mode === 2 ? {50: '无限波次'} : mode === 1
    ? Object.fromEntries(catalog.stages.map(id => [id, '第 ' + (Math.floor(id / 10) + 1) + '–' + (id % 10 + 1) + ' 关']))
    : Object.fromEntries(catalog.maps.map(m => [m.id, m.name || '场地 ' + m.id]));
  // 0 stands for a delay that the relay finds when a match begins. A relay that cannot do so never says `auto`.
  const delays = c => ({...(rev >= 2 && {0: c.auto ? `自动（当前 ${c.delay} 帧）` : '自动'}),
    ...Object.fromEntries(Array.from({length: 8}, (_, i) => [i + 1, i + 1 + ' 帧']))});
  // Whether the next match uses rollback, and why not if somebody may wonder. The relay decides when the match begins, by
  // the same rules. `only`: there is no choice.
  function syncing({config: c, players, slot}) {
    if (c.mode) return {only: true, why: '闯关和生存只有锁步。'};
    if (rev < 3) return {only: true, why: '联机服务的版本较旧，只有锁步。'};
    if (!c.rollback) return {};
    const without = players.filter(p => !p.rb);
    if (without.length) {
      const names = without.map(p => p === players[slot] ? '你' : p.name).join('、');
      return {why: `${names}的游戏不支持回滚，本局改用锁步。`};
    }
    if (new Set(players.map(p => p.rb)).size > 1) return {why: '各人的回滚版本不同，本局改用锁步。'};
    return {rollback: true};
  }
  // Whether the host can change the guests of the room here, and why not if somebody may wonder. Undefined if there is
  // nothing to choose.
  function inviting({players, slot, edition}) {
    const others = game.guestsFor(edition);
    if (!room.build || players[slot].id === undefined || !(guests.length || others.length)) return;
    if (!players.every(({id}) => id !== undefined)) return {why: '有人的游戏版本较旧，不能在准备区改互联。'};
    // The host can get them from somebody in the room first.
    const gives = of => exchange.reachable() && !exchange.problem() && holders(of).some(({away}) => !away);
    if (!guests.length && others.map(key => 'guest:' + key).some(of => game.lacksFiles(of) && !gives(of)))
      return {why: `这个网站没有${game.guestLabel(edition)}的文件，房间里也没有人能给，不能打开互联。`};
    return {open: true};
  }
  // What is missing, before this player gets it from the others.
  function renderAsking() {
    const {sets} = asking, whole = sets.reduce((sum, of) => sum + weights[of], 0), {own} = fetching ?? {};
    if (room) byId('netTitle').textContent = heading('缺少文件');
    main.innerHTML = `<div class="fetch">
      <b>${room && !own ? '房主改了互联，' : ''}这个网站没有 ${esc(titles(sets))}</b>
      <span>房间里的人可以传给你，最多约 ${whole} MB。能直连就直接传，否则经联机服务转交，慢一些。</span>
      <small>先取玩法数据，随后就能${room ? '回到准备区' : '进房间选角色'}，图片和声音在准备的时候接着取。取到的文件存在这个浏览器里，下次不用再传。</small></div>
    <footer><button id="netLeave">${own ? '不打开了' : room ? '退出房间' : '取消连接'}</button><div class="spacer"></div><button id="netFetch" class="primary">${room ? '取文件' : '取文件并加入'}</button></footer>`;
    byId('netLeave').onclick = own ? follow : leave;
    byId('netFetch').onclick = () => {
      const {done} = asking;
      asking = null;
      agreed = [...new Set([...agreed, ...sets])];
      try { localStorage.setItem('lf2_net_fetch', agreed.join()); } catch {}
      render();
      done();
    };
  }
  // The room, as long as this page cannot play in it yet.
  function renderFetching() {
    const {players, slot} = room, giveUp = fetching.own && !fetching.loading;
    byId('netTitle').textContent = heading(fetching.problem ? '不能一起玩' : fetching.sets.length ? '正在取文件' : '正在载入');
    main.innerHTML = `<div class="row"><span>房间号 <strong>${esc(room.code)}</strong></span><div class="spacer"></div><small>${players.length} / 4 人</small></div>
    <div class="seats">${players.map((player, i) => `<div class="seat">
      <b>P${i + 1}</b><span title="${esc(player.name)}">${esc(player.name)}${i === slot ? ' <small>我</small>' : ''}${i ? '' : ' <small>房主</small>'}</span>
      <span id="netFrom${i}"></span><span></span>
      <span><small>${!player.connected ? '掉线' : player.stale ? '取文件' : '已就绪'}</small></span></div>`).join('')}</div>
    <div class="fetch"><b id="netFetchWhat"></b><progress id="netFetchBar" max="1"></progress><small id="netFetchLeft"></small></div>
    <footer><button id="netLeave">退出房间</button><div class="spacer"></div>${giveUp ? '<button id="netStay">不打开了</button>' : ''}</footer>`;
    byId('netLeave').onclick = leave;
    if (giveUp) byId('netStay').onclick = follow;
    showFetching();
  }
  function showFetching() {
    const what = byId('netFetchWhat'), bar = byId('netFetchBar'), left = byId('netFetchLeft');
    if (!what || !fetching) return;
    const {of, here = 0, total = 0, loading, sets, problem} = fetching;
    bar.hidden = !!problem;
    room.players.forEach((player, i) => {
      const from = byId('netFrom' + i);
      if (from) from.textContent = !sets.some(of => window.lends(player.share, of)) ? '' : near?.isOpen(player.id) ? '直接传给你' : '可以传给你';
    });
    if (problem) {
      what.textContent = problem;
      left.textContent = '可以留在房间里，等房主改回来，也可以退出房间。';
      return;
    }
    const nobody = !loading && !sets.some(of => holders(of).some(({away}) => !away));
    what.textContent = !loading ? `正在取 ${titles([of ?? sets[0]])} 的玩法数据` : sets.length ? '玩法数据已到齐，正在载入' : '正在更换互联的角色';
    const trouble = nobody ? '房间里现在没有人能传给你' : exchange.trouble();
    left.textContent = loading ? '' : trouble ? `${trouble}，会自动再试`
      : total ? `${megabytes(here)} / ${megabytes(total)} MB${here < total ? wait(total - here) : ''}` : '正在读取文件清单';
    if (total && !loading) bar.value = here / total;
    else bar.removeAttribute('value');
  }
  // The pictures and sounds that come behind the room.
  function showLeft() {
    const place = byId('netLeft');
    if (!place) return;
    const {bytes} = game.getLoading()?.borrowed ?? {bytes: 0};
    const nobody = lent.some(of => !exchange.isComplete(of) && !holders(of).some(({away}) => !away));
    const trouble = nobody ? '能给的人现在不在房间里' : exchange.trouble();
    const straight = lent.some(of => holders(of).some(({ask}) => ask));
    place.textContent = !bytes ? '' : trouble ? `图片和声音还差 ${megabytes(bytes)} MB，${trouble}`
      : `正在从房间里${straight ? '直接' : ''}取图片和声音，还差 ${megabytes(bytes)} MB${wait(bytes)}`;
  }
  function render() {
    clearTimeout(redraw);
    // A button that is replaced while it is held down never gets its click, and neither does the new one. News from the
    // room can come at any time, so they wait until it is let go.
    if (room && !busy && main.querySelector('button:active')) {
      redraw = setTimeout(render, 30);
      return;
    }
    if (asking) return renderAsking();
    if (busy) {
      main.innerHTML = '<footer><button id="netLeave">取消连接</button></footer>';
      byId('netLeave').onclick = leave;
      return;
    }
    if (!room) return home();
    if (fetching) return renderFetching();
    const current = view(), {slot, players, config: c, phase, edition} = current;
    const {rollback, why, only} = syncing(current);
    const lobby = phase === 'lobby';
    const host = slot === 0;
    const along = inviting(current);
    const hints = [why, host && lobby && along?.why].filter(Boolean).join('');
    const mine = players[slot];
    byId('netTitle').textContent = heading(({lobby: '准备区', playing: '对局中', waiting: '等待重连', sync: '同步中'})[phase]);
    c.hp ??= 500;
    const rule = (key, label, list, value = c[key], fixed = false) =>
      `<label class="rule-${key}">${label}${select(key, label, list, value, fixed || !host || !lobby)}</label>`;
    const seats = [...players, ...c.bots].map((player, i) => {
      const bot = i >= players.length, own = slot === i;
      const editable = lobby && (bot ? host : own);
      const num = i - players.length;
      const tag = bot ? '电脑' : esc(player.name) + (own ? ' <small>我</small>' : '');
      const state = bot ? (editable ? `<button class="remove" data-remove="${num}">移除</button>` : '<small>电脑</small>')
        : '<span>' + (!player.connected ? '<small>掉线</small>' : player.stale ? '<small>取文件</small>' : links && !own ? `<small id="netWay${i}"></small>` :
            player.ready ? '<small class="ready">已准备</small>' : '<small>未准备</small>') +
          (rev >= 2 ? `<small class="trip" id="netTrip${i}" title="往返延迟，20 次里有 19 次不超过"></small>` : '') + '</span>';
      const team = c.mode ? '同队' : teams[player.team];
      return `<div class="seat">
        <b>${bot ? 'AI' : 'P' + (i + 1)}</b><span title="${esc(player.name || '电脑')}">${tag}${i === 0 ? ' <small>房主</small>' : ''}</span>
        ${editable ? cast('fighter-' + i, '角色 ' + (i + 1), player.fighter) : '<span>' + esc(player.stale ? '还没选' : fighters[player.fighter] ?? '未知角色') + '</span>'}
        ${editable && !c.mode ? select('team-' + i, '队伍 ' + (i + 1), {1:teams[1],2:teams[2],3:teams[3],4:teams[4]}, player.team) : '<span>' + team + '</span>'}
        ${state}</div>`;
    });
    const ready = players.length >= 2 && players.every(p => p.ready && p.connected);
    const away = esc(players.filter(p => !p.connected).map(p => p.name).join('、'));
    const late = esc(players.filter(p => p.stale && p !== mine).map(p => p.name).join('、'));
    const status = match?.rollback && away ? `${away} 掉线了，对局最多再等 45 秒` :
      lobby ? (eager ? '对局文件到齐后自动准备' : players.length < 2 ? '点击房间号复制，邀请朋友加入' : late ? `${late} 还在取这个版本的文件` :
      ready ? (host ? '全员已准备' : '等待房主开始') : '选好角色后请准备，修改规则需重新准备') :
      phase === 'waiting' ? '对局已暂停，掉线席位保留 45 秒' : '每位玩家使用自己的 1P 键位。打开面板时停止本机输入。';
    main.innerHTML = `<div class="row">
      <button class="invite" id="netCopy" title="复制房间号">房间号 <strong>${esc(room.code)}</strong> <small>复制</small></button>
      <div class="spacer"></div><small>${players.length} / 4 人</small></div>
    <div class="fields rules">
      ${rule('mode', '玩法', modes)}${rule('map', c.mode ? '关卡' : '地图', maps(c.mode))}
      ${rule('difficulty', '难度', {2:'简单', 1:'普通', 0:'困难', '-1':'疯狂'})}
      ${c.mode ? '' : rule('hp', '血量', health)}
      ${along ? rule('guests', '互联', {0: '关闭', 1: game.guestLabel(edition) ?? '别的版本的角色'}, Number(guests.length > 0), !along.open) : ''}
      ${rule('sync', '同步方式', {...(!only && {1: '回滚'}), 0: '锁步'}, Number(!only && !!c.rollback), only)}
      ${rollback ? rule('delay', '输入缓冲', {0: '回滚时不使用'}, 0, true) : rule('delay', '输入缓冲', delays(c), c.auto ? 0 : c.delay)}
      ${hints ? `<small id="netWhy">${esc(hints)}</small>` : ''}
    </div>
    <div class="seats">${seats.join('')}</div>
    <div class="row"><small>${status}</small><div class="spacer"></div>
      ${host && lobby && seats.length < 8 && c.bots.length < 6 ? '<button id="netBot">＋ 添加电脑</button>' : ''}</div>
    ${lent.length ? '<small id="netLeft"></small>' : ''}
    <footer><button id="netLeave">退出房间</button><div class="spacer"></div>
      ${lobby ? `<button id="netReady"></button>
      ${host ? `<button id="netStart" class="primary" ${ready ? '' : 'disabled'}>开始游戏</button>` : ''}` :
      '<button class="primary" id="netBack">返回游戏</button>'}
    </footer>`;
    byId('netCopy').onclick = async () => {
      try { await navigator.clipboard.writeText(room.code); notice('房间号已复制'); }
      catch { notice('请手动复制房间号 ' + room.code); }
    };
    byId('netLeave').onclick = leave;
    showTrips();
    showLeft();
    if (!lobby) {
      byId('netBack').onclick = hide;
      return;
    }
    showReady();
    byId('netReady').onclick = () => {
      game.unlockAudio();
      notice();
      if (mine.ready || percent === null) return send({type: 'ready', ready: !mine.ready});
      eager = !eager;
      render();
    };
    if (host) byId('netStart').onclick = () => { game.unlockAudio(); send({type: 'start'}); };
    // What is on the screen can be some changes behind. A computer that is gone by now is left alone.
    const bots = [...c.bots];
    const rules = patch => change('config', Object.assign(c, patch));
    if (byId('netBot')) byId('netBot').onclick = () => {
      if (players.length + c.bots.length < 8 && c.bots.length < 6)
        rules({bots: [...c.bots, {fighter: catalog.fighters[0], team: c.mode ? 1 : 2}]});
    };
    for (const button of main.querySelectorAll('[data-remove]'))
      button.onclick = () => rules({bots: c.bots.filter(bot => bot !== bots[button.dataset.remove])});
    for (const el of main.querySelectorAll('select:enabled')) {
      el.onchange = () => {
        const [,key,index] = el.id.split('-');
        const value = Number(el.value);
        if (key === 'mode') {
          rules({mode: value, map: defaultMap(value)});
          return render(); // The other choices depend on it.
        }
        if (key === 'sync') {
          rules({rollback: value ? true : undefined}); // The relay does not name it either when it is off.
          return render();
        }
        if (key === 'delay') return rules(value ? {auto: false, delay: value} : {auto: true});
        if (key === 'guests') return invite(value ? game.guestsFor(edition) : []);
        if (!index) return rules({[key]: value});
        const seat = Number(index) === slot ? mine : bots[index - players.length];
        seat[key] = value;
        if (seat === mine) change('select', {team: mine.team, fighter: mine.fighter});
        else rules({});
      };
    }
  }
  const defaultMap = mode => mode === 0 && catalog.maps.some(m => m.id === 2) ? 2 : Number(Object.keys(maps(mode))[0]);

  // A room is compatible only when its engine and gameplay data match. The engine says what stands for both, the
  // same way in a browser and on a desktop, so that the two can share a room. It reads the game data themselves:
  // where the files come from and how they were packed makes no difference. The relay only compares it.
  // The guests count as well, in the order that the room has them in. `anew`: the files are others than before.
  async function load({edition, guests: along = []}, anew = false) {
    if (anew || game.getEdition() !== edition || !same(along, game.getGuests()) || !game.isReady()) await game.switchEdition(edition, along);
    if (!Module._lf2_web_online_play) throw new Error('引擎未更新，请重新构建游戏');
    catalog = JSON.parse(Module.UTF8ToString(Module._lf2_web_online_options()));
    if (!same(along, catalog.guests)) throw new Error('引擎还不能带着别的版本的角色联机，请重新构建游戏');
    const data = manifest();
    fighters = Object.fromEntries(catalog.fighters.map(id => {
      const {characters} = id < span ? data : data.guests[Math.floor(id / span) - 1];
      const entry = characters.find(c => c.id === id % span);
      return [id, entry?.nameZh || entry?.name || '角色 ' + id];
    }));
    build = ownBuild();
  }
  const ownBuild = () => Module.UTF8ToString(Module._lf2_web_online_build());
  // What this page says about itself when it takes a seat.
  function hello(build, fighter) {
    const rb = Module.rollback?.rules?.(); // The version of its rollback, if it has any that a room can use.
    return {v: 1, edition: target.edition, build, name, fighter, hold: 1, ...(rb && {rb}),
      ...(rb && direct && window.RTCPeerConnection && {rtc: 1}), ...(exchange.reachable() && {files: 1, share: exchange.share()})};
  }

  // Finds out what this page has to get from others before it can play in the room, and loads the edition if that is
  // nothing. `found` is what the relay says about a room that somebody is about to enter.
  async function lacking(found) {
    const {edition, guests = [], build: theirs} = target;
    const sets = await exchange.lacks(edition, guests, !theirs);
    // The engine is there in any case, and what stands for it. Files cannot make up for another one.
    const fits = own => !theirs || own.slice(0, 2) === theirs.slice(0, 2) && own.slice(4, 12) === theirs.slice(4, 12);
    const stranger = () => new Error('你的网页与房间的引擎版本不同，不能一起玩。请双方都更新到最新');
    if (!sets.length) {
      await load(target);
      if (!theirs || build === theirs) return [];
      if (!fits(build)) throw stranger();
      // What others gave may be from another time than what the room has.
      sets.push(...await exchange.given(edition, guests));
      if (!sets.length) throw new Error(`这个网站的 ${titles([edition, ...guests.map(guest => 'guest:' + guest)])} 与房间的玩法数据不同，不能一起玩`);
    } else if (!theirs) throw new Error(`这个网站没有 ${titles(sets)}。先加入有它的房间，把文件取齐`);
    else if (!fits(ownBuild())) throw stranger();
    const missing = `这个网站没有 ${titles(sets)}，`;
    if (!exchange.reachable()) throw new Error(missing + '这个联机服务也不能转交文件');
    if (exchange.problem()) throw new Error(missing + '也不能向别人取。' + exchange.problem());
    if (!found) return sets;
    const none = sets.filter(of => !window.lends(found.share, of));
    if (none.length) throw new Error(`这个网站没有 ${titles(none)}，房间里现在也没有人能给`);
    return sets;
  }
  // Gets what the engine has to have, and then sits down for good.
  async function fetchFiles() {
    const mine = fetching;
    if (mine.begun) return;
    mine.begun = true;
    try {
      await exchange.take(mine.sets, state => {
        Object.assign(mine, state);
        showFetching();
      });
      if (fetching !== mine) return;
      mine.loading = true;
      showFetching();
      await load(target, true);
      if (fetching !== mine) return;
      if (build !== target.build) {
        await exchange.forget(mine.sets); // Or it would be the same the next time.
        throw new Error('取来的文件与房间的玩法数据还是不同，不能一起玩');
      }
      fetching = null;
      if (room && !busy) enterRoom();
    } catch (error) {
      if (fetching !== mine || leaving) return;
      // While the line is broken, the relay hears of it as soon as this page is back.
      farewell = error.message;
      if (busy) return;
      notice(farewell, true);
      depart();
    }
  }
  // The relay still takes this player for one without the files. The fighter it has for now may not even exist.
  function enterRoom() {
    if (!chosen) send({type: 'select', team: room.players[room.slot].team, fighter: catalog.fighters[0]});
    settled = chosen = true;
    send({type: 'build', build});
    collect();
    render();
  }
  // The room has other guests now, or the relay does not take those that this page has loaded for it, see invite(). Who
  // cannot have them may stay, because the host can change the guests again.
  async function follow() {
    const mine = fetching = {sets: [], loading: true, begun: true};
    settled = false;
    asking = null;
    lineup = '';
    eager = false;
    render();
    try {
      const {edition, guests: along = []} = target;
      if (along.length && !same(along, game.guestsFor(edition))) throw new Error(`当前网页不支持“${titles(along)}”的角色`);
      lent = await exchange.given(edition, along);
      if (fetching !== mine) return;
      const sets = await lacking();
      if (fetching !== mine) return;
      if (sets.length) {
        show();
        if (!await agree(sets, () => fetching === mine)) return;
        Object.assign(mine, {sets, loading: false, begun: false});
        lookNear();
        render();
        return fetchFiles();
      }
      fetching = null;
      if (room && !busy) enterRoom();
    } catch (error) {
      if (fetching !== mine) return;
      mine.problem = error.message;
      render();
      show();
    }
  }
  // The host changes the guests of the room. They are loaded here first, because what the engine says about them is what
  // everybody else has to have. What the site lacks comes from somebody in the room. If the line breaks before the relay
  // knows, or the host gives up, it stays as it was.
  async function invite(along) {
    const mine = fetching = {sets: [], loading: true, begun: true, own: true}, {config} = view();
    const rules = {...config, bots: config.bots.map(homeward)};
    const {edition} = target;
    render();
    try {
      const sets = await exchange.lacks(edition, along);
      if (fetching !== mine) return;
      if (sets.length) {
        if (!await agree(sets, () => fetching === mine)) return;
        Object.assign(mine, {sets, loading: false});
        lookNear();
        render();
        await exchange.take(sets, state => {
          Object.assign(mine, state);
          showFetching();
        });
        if (fetching !== mine) return;
        mine.loading = true;
        render();
      }
      await load({edition, guests: along}, sets.length > 0);
      if (fetching !== mine) return;
      // Nobody can play a guest who is gone. The first fighter takes the place.
      send({type: 'guests', guests: along, build, config: rules, fighter: catalog.fighters[0]});
      beat();
      mine.until = pings;
    } catch (error) {
      if (fetching !== mine) return;
      notice(error.message, true);
      follow();
    }
  }
  // Asks the player before anything comes from others, unless that has been answered. False if it does not matter any more.
  async function agree(sets, current) {
    if (!sets.every(of => agreed.includes(of))) {
      notice();
      await new Promise(done => {
        asking = {sets, done};
        render();
      });
    }
    return current();
  }

  function send(data) {
    if (socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify(data));
  }
  function post(type, data = {}) {
    if (!adrift) send({type, ...data, game: match.game, epoch: match.epoch});
  }
  function tell(type, data) {
    if (match.rollback) told = {type, data};
    post(type, data);
  }
  function check(at = frame) {
    post('check', {frame: at, hash: Module._lf2_web_online_hash() >>> 0});
  }
  function finish() {
    finished = true;
    post('finish', {frame, hash: Module._lf2_web_online_hash() >>> 0, result: game.getState().onlineResult});
  }
  function input(n) {
    const keys = modal.open || document.hidden ? 0 : Module._lf2_web_online_input();
    post('input', {frame:n, keys});
  }
  // The relay may have been ahead of the result when the line broke. Nothing can be played after it, so the state there
  // is what everybody has in common, and the result is told again once the match goes on.
  function sync() {
    if (frame < match.frame && !over) {
      notice('正在恢复对局 · ' + frame + ' / ' + match.frame + ' 帧');
      // Bound the request rate even on loopback, including the smaller UDP batches.
      const current = match;
      setTimeout(() => {
        if (match === current && room?.phase === 'sync') post('replay', {from:frame+1});
      }, 10);
    } else {
      Module._lf2_web_online_catchup(0);
      clearInput();
      whenLoaded(() => check(match.frame));
    }
  }
  // The match goes on once everybody has checked in, so do that with the battle loaded.
  // Loading needs a visible page; a hidden one must not keep the others waiting.
  function whenLoaded(done) {
    const current = match, start = now();
    const poll = () => {
      if (match !== current) return;
      const {scene, missingFiles} = game.getState();
      if (scene !== 3 && !missingFiles || document.hidden || now() - start > 30000) return done();
      notice(missingFiles ? `正在下载对局文件，还差 ${missingFiles} 个` : '正在加载战斗资源');
      setTimeout(poll, 50);
    };
    poll();
  }
  // Plays the frames of a rollback match whose time has come, and passes on what the others have to know. That goes on
  // after the result, because somebody may still miss the last input of this computer, until the relay ends the match.
  // Datagrams take every way there is. A relay that has not been heard for a while gets none: they would pile up on the
  // way and arrive all at once, which is more than it allows.
  function drive(time) {
    const {rollback} = Module;
    if (modal.open || document.hidden) rollback.clearInput();
    rollback.advance(time);
    const datagrams = rollback.takeDatagrams();
    for (const {to, data} of datagrams) links?.send(to, data);
    if (Date.now() - lastMessage < 2000) {
      const out = datagrams.map(({to, data}) => [to, btoa(String.fromCharCode(...data))]);
      // So many fit into one packet, if a bridge on this computer sends them on over UDP.
      while (out.length) post('dgram', {out: out.splice(0, 12)});
    }
    const phase = rollback.phase();
    if (phase === 'desync') {
      finished = true;
      tell('desync', {frame: rollback.stats().desyncFrame});
    } else if (phase === 'over' && !over) {
      over = true;
      tell('finish', rollback.outcome());
    }
  }
  // The others would soon have to wait for a page that stands still, and a hidden one is not drawn. What arrives from them
  // sets its pace, see receive(). This is for the times when nothing does: the timers of a page come once a second or less
  // while it is hidden, those of a worker several times.
  function wind(running) {
    clock?.terminate();
    clock = running ? new Worker('data:text/javascript,setInterval(() => postMessage(0), 16)') : null;
    if (running) clock.onmessage = () => { if (document.hidden) attempt(play); };
  }
  // Frames wait in the engine for their time, so that the unevenness of the network is not on the screen. In a hidden
  // page nothing calls for them, and nobody sees them: there they are played as they arrive.
  function pace(paced = rev >= 2 && !document.hidden) {
    if (!match || match.rollback) return;
    Module._lf2_web_online_pace(Number(paced));
    play();
  }
  // Plays the frames whose time has come. The states are compared right after the frame that they belong to.
  function play(time = performance.now()) {
    if (match?.rollback && !finished) return drive(time);
    while (match && !finished) {
      const result = Module._lf2_web_online_play(time);
      if (!result) return;
      if (result < 0) throw new Error('引擎无法推进对局');
      frame++;
      over = result === 2;
      if (over) finish();
      else if (frame % 60 === 0) check();
    }
  }
  function attempt(work) {
    try {
      work();
    } catch (err) {
      if (match) {
        broken = err.message;
        tell('abort');
        finished = true; // Nothing more of it is played until the relay has ended it.
      } else leave();
      notice(err.message, true);
      show();
    }
  }
  function prepare(msg) {
    const {mode, map, difficulty, hp = 500} = msg.config;
    if (!Number.isInteger(msg.config.delay) || msg.config.delay < 1 || msg.config.delay > 8 ||
        !Array.isArray(msg.slots) || msg.slots.length < 2 || msg.slots.length > 8)
      throw new Error('服务返回的对局设置无效');
    if (match?.rollback) stopMatch();
    near?.close(); // From now on the line is for the match.
    near = null;
    pace(false); // What is still waiting belongs to the time before the break.
    broken = undefined;
    const restart = !match || match.game !== msg.game || frame > msg.frame || finished && !over;
    match = msg;
    if (!same(msg.guests, guests)) throw new Error('对局带着的版本与本页不同，请退出房间后重新加入');
    if (msg.rollback) return prepareRollback(msg);
    if (restart) {
      over = finished = false;
      frame = 0;
      // The health is named for one match. An engine without the choice only knows 500.
      if (!(Module._lf2_web_online_start_hp ? Module._lf2_web_online_start_hp(hp) : hp === 500))
        throw new Error('当前版本不支持该血量，请重新构建游戏');
      if (!Module._lf2_web_online_begin(mode, map, difficulty, msg.seed, msg.slot, ...msg.slots)) throw new Error(refusal(msg));
    }
    if (frame < msg.frame && !over) Module._lf2_web_online_catchup(1);
    sync();
  }
  // The engine does not take the match. The relay does not know who there is in each edition, so it passes any number on.
  function refusal({slots}) {
    const nobody = slots.findIndex(slot => slot && !Object.hasOwn(fighters, (slot & 0xffff) + span * (slot >>> 25)));
    if (nobody < 0) return '当前版本不支持该地图、关卡或角色';
    const who = nobody < room.players.length ? 'P' + (nobody + 1) : '电脑 ' + (nobody - room.players.length + 1);
    return `${who} 选的角色不存在，本局没有开始。换一个角色再准备`;
  }
  function prepareRollback(msg) {
    const {rollback} = Module, {mode, map, difficulty, hp = 500} = msg.config, {seed, slot, slots} = msg;
    over = finished = false;
    if (!rollback.beginRoom({mode, map, difficulty, hp, seed, slot, slots})) throw new Error(refusal(msg));
    clearInput();
    connectDirectly();
    whenLoaded(() => tell('check', {frame: 0, hash: rollback.startHash()}));
  }
  function connectDirectly() {
    const {players, slot} = room, {rtc} = players[slot];
    if (rev < 5 || !rtc) return;
    links = window.openDirect({
      RTCPeerConnection: window.RTCPeerConnection, slot,
      stun: stunAddress(),
      seats: players.flatMap((player, seat) => seat !== slot && player.rtc === rtc ? [seat] : []),
      signal: (to, data) => post('signal', {to, data}),
      receive: (from, bytes) => attempt(() => takeIn(from, bytes)),
    });
  }
  function takeIn(from, bytes) {
    Module.rollback.receive(from, bytes);
    if (document.hidden) play();
  }
  function advance(n, keys) {
    if (n !== frame + 1) throw new Error('对局帧顺序异常');
    const result = Module._lf2_web_online_step(n, ...keys);
    if (!result) throw new Error('引擎无法推进对局');
    frame = n;
    over = result === 2;
  }
  function stopMatch() {
    links?.close();
    links = told = null;
    gone.clear();
    if (match) match.rollback ? Module.rollback.end() : Module._lf2_web_online_end();
    wind(false);
    match = null;
    frame = 0;
    over = finished = false;
  }
  function receive(m) {
    if (farewell && m.type !== 'left') {
      // It may have come up while the line was broken. With its seat back, this page can leave.
      if (m.type === 'seat') depart();
      else if (m.type === 'error' && !leaving) reset(farewell);
      return;
    }
    if (m.type === 'pong') {
      trips = [...trips.slice(-39), (now() - m.time) >>> 0];
      if (m.rtts) reported = m.rtts;
      showTrips();
      if (++pongs === draft.until) {
        const before = JSON.stringify(view());
        draft = {};
        if (JSON.stringify(view()) !== before) render(); // The relay has turned something down.
      }
      if (fetching?.until === pongs) follow(); // It has not taken the guests, or the room would have come first.
    } else if (m.type === 'error') {
      if (busy || adrift) return reset(m.error);
      notice(m.error, true);
      show();
    } else if (m.type === 'seat') {
      resume = {ticket: m.ticket, ...target};
      store('resume', JSON.stringify(resume));
      exchange.enter({pass: m.pass, holders, most: () => room?.phase === 'lobby' ? 1 << 20 : 256 << 10});
      rev = m.rev ?? 1;
      stun = m.stun;
      trips = []; // Until now this page was busy with loading the edition, which is not the fault of the line.
      deadline = 0;
      notice();
    } else if (m.type === 'left') {
      reset(farewell);
    } else if (m.type === 'room') {
      const moved = !same(m.guests, guests) || !!m.build && !!room && m.build !== target.build;
      if (moved) {
        // An older relay does not hear that a new room should have guests, and nobody would see them. Otherwise it is the
        // host who has changed them, which only happens between matches.
        if (!m.build || m.phase !== 'lobby') {
          farewell = rev < 4 ? '联机服务的版本较旧，房间不能带上别的版本的角色。更新服务，或者不带他们再创建'
            : '房间带着的版本与本页不同，请重新加入';
          notice(farewell, true);
          return depart();
        }
        guests = m.guests ?? [];
        target = {edition: m.edition, ...(guests.length && {guests}), build: m.build};
        resume = {ticket: resume.ticket, ...target};
        store('resume', JSON.stringify(resume));
        draft = {}; // The numbers of the fighters may be others now.
      }
      m = {...m, players: m.players.map(inward), config: {...m.config, bots: m.config.bots.map(inward)}};
      const entering = busy || adrift, before = room;
      const giving = () => lent.filter(of => holders(of).some(({away}) => !away)).join(), gave = room && !entering ? giving() : '';
      if (room && m.players.length > room.players.length) notice();
      if (room?.players.length !== m.players.length) reported = []; // The seats have moved up.
      // Everybody has to look at new rules or players before being ready. The host has seen the rules already.
      if (room?.players.length !== m.players.length ||
          m.slot && JSON.stringify(room.config) !== JSON.stringify(m.config)) eager = false;
      room = m;
      busy = adrift = false;
      if (near) m.players.forEach(({id, connected}) => {
        if (connected && !before?.players.find(player => player.id === id)?.connected) near.again(id);
      });
      if (giving() !== gave) game.retryFiles();
      if (moved) {
        follow();
        if (m.slot) notice('房主改了互联，换好后请重新准备');
      } else if (fetching) fetchFiles();
      else if (!settled) enterRoom();
      if (m.phase === 'lobby' && !fetching) {
        collect();
        // Another player has changed fighter after this one was ready. A change of one's own is on the way until the relay
        // has answered.
        if (percent !== null && m.players[m.slot].ready && !eager && !draft.until) {
          eager = true;
          send({type: 'ready', ready: false});
        }
      }
      // A match may have ended on another client while we were offline. One with rollback always has.
      if (m.phase === 'lobby') {
        if (match?.rollback) notice('连接断开过，本局已结束', true);
        stopMatch();
      }
      if (match?.rollback) catchUp(before, entering);
      lock(true);
      if (m.phase === 'waiting') {
        notice('等待队友重新连接');
        clearInput();
      }
      lookNear();
      render();
      if (m.phase === 'waiting' || entering && !match?.rollback) show();
    } else if (m.type === 'signal' && m.game === undefined) {
      near?.hear(m.from, m.data);
    } else if (m.type === 'give') {
      exchange.give(m.id);
    } else if (m.type === 'prepare') {
      prepare(m);
    } else if (m.type === 'ended') {
      let text = m.reason;
      // Somebody closed the page or loaded it again. The relay says which seat, the room still has the name.
      const away = m.result == null && Number.isInteger(m.from) && room?.players[m.from];
      if (away) text = `${away.name} 离开了对局，本局已结束`;
      if (m.result != null) text = room.config.mode ? (m.result === 1 ? '合作通关' : '挑战结束') :
        (teams[m.result] ? teams[m.result] + '获胜' : '平局');
      stopMatch();
      notice(m.result == null && broken || text, m.result == null);
      show();
    } else if (match && match.game === m.game && match.epoch === m.epoch) {
      if (m.type === 'history') {
        const bytes = Uint8Array.from(atob(m.data), ch => ch.charCodeAt(0));
        if (!bytes.length || bytes.length % 4 || m.from !== frame + 1 || frame + bytes.length / 4 > match.frame)
          throw new Error('恢复记录不完整');
        for (let i = 0; i < bytes.length && !over; i += 4) advance(frame + 1, bytes.subarray(i,i+4));
        sync();
      } else if (m.type === 'go') {
        if (clock) return; // Said again for a page that was away. The match has begun already.
        notice();
        hide();
        if (match.rollback) {
          Module.rollback.start();
          return wind(true);
        }
        pace();
        if (over) finish();
        else for (let i = 1; i <= match.config.delay; i++) input(frame + i);
      } else if (m.type === 'frame' && !finished) {
        if (!Module._lf2_web_online_receive(performance.now(), m.frame, ...m.keys)) throw new Error('对局帧顺序异常');
        play();
        // The input does not wait for its frame to be played. That would make the way to the relay longer.
        if (!finished) input(m.frame + match.config.delay);
      } else if (m.type === 'dgram' && match.rollback) {
        for (const data of m.data) {
          const text = atob(data.replace(/-/g, '+').replace(/_/g, '/')); // Other clients may use either alphabet.
          Module.rollback.receive(m.from, Uint8Array.from(text, ch => ch.charCodeAt(0)));
        }
        if (document.hidden) play();
      } else if (m.type === 'signal') {
        links?.hear(m.from, m.data);
      }
    }
  }

  // Somebody has come back to a rollback match, which may be this page, or has lost the line to the relay.
  function catchUp(before, back) {
    room.players.forEach(({connected}, seat) => {
      if (!connected) return gone.set(seat, gone.get(seat) ?? Date.now() + 45000);
      gone.delete(seat);
      if (back || !before.players[seat]?.connected) links?.again(seat);
    });
    if (back && told) post(told.type, told.data);
  }

  function disconnect() {
    clearTimeout(retry);
    clearTimeout(leaving);
    leaving = null;
    clearInterval(heartbeat);
    const old = socket;
    socket = null;
    old?.close();
    if (fetching?.own) fetching = asking = null;
    trips = [];
    reported = [];
    showTrips();
    draft = {};
    pings = pongs = 0;
  }
  function reset(error) {
    const unseen = adrift; // The match was still on the screen.
    disconnect();
    stopMatch();
    adrift = false;
    resume = room = asking = fetching = opened = null;
    const part = lent.filter(of => !exchange.isComplete(of));
    exchange.leave();
    farewell = broken = undefined;
    lookNear();
    lineup = '';
    eager = false;
    store('resume', '');
    deadline = 0;
    busy = false;
    lock(false);
    render();
    notice(error, !!error);
    if (unseen) show();
    if (lent.length) {
      astray = true;
      returning = goBack(part).catch(() => {}).finally(() => { astray = false; });
    }
    lent = [];
  }
  // Without the room nothing more comes from the others, and a part of an edition is not worth playing.
  async function goBack(part) {
    if (game.isReady() && !game.getLoading()?.borrowed.bytes) return;
    await game.switchEdition(before.edition, before.guests);
    if (!room && !busy && part.length && !message.textContent) notice(`${titles(part)} 还没有取齐，已换回原来的版本。下次进有它的房间时接着取`);
  }
  function leave() {
    if (!room || socket?.readyState !== WebSocket.OPEN) return reset();
    if (leaving) return;
    notice('正在退出房间…');
    depart();
  }
  function depart() {
    // A native bridge may still be polling. Keep it alive until the relay
    // removes this seat, instead of leaving a disconnected player behind.
    leaving = setTimeout(() => reset(farewell ?? '未收到退出确认，席位会在断线后自动释放'), 3500);
    send({type:'leave'});
  }
  function reconnect() {
    disconnect();
    if (!resume) return reset('无法连接联机服务，请检查服务地址和端口');
    if (!deadline) deadline = Date.now() + 45000;
    if (Date.now() >= deadline) return reset('重连超时，请重新加入房间');
    notice('连接断开，正在重试 · 剩余 ' + Math.ceil((deadline - Date.now()) / 1000) + ' 秒');
    if (match?.rollback && rev >= 5) {
      adrift = true;
      label();
      heartbeat = setInterval(keepUp, 500);
    } else {
      clearInput();
      busy = true;
      render();
      show();
    }
    retry = setTimeout(() => connect('resume', resume), 1200);
  }
  // `aim` is the room that this page wants to have or comes back to. Of one that it enters the relay tells more.
  function connect(type, aim) {
    disconnect();
    let ws;
    try {
      const url = new URL(server);
      if (!['ws:','wss:'].includes(url.protocol) || url.username || url.password) throw new Error();
      ws = socket = new WebSocket(url);
    } catch { return reset('请输入有效的 ws:// 或 wss:// 服务地址'); }
    store('server', server);
    lastMessage = Date.now();
    const join = async ({edition, guests: along = [], build: theirs}, found) => {
      try {
        if (!Object.hasOwn(editions, edition)) throw new Error('无法识别的游戏版本');
        if (along.length && !same(along, game.guestsFor(edition)))
          throw new Error(`房间带着“${along.map(key => editions[key] ?? key).join('、')}”的角色，当前网页不支持`);
        notice('正在校验 ' + editions[edition] + ' 的游戏数据…');
        // Going back may still need something that is complete, which does not count in a room, see lend().
        await returning;
        if (socket !== ws) return;
        await (opened ??= exchange.prepare(server, sharing));
        if (socket !== ws) return;
        guests = along;
        target = {edition, ...(along.length && {guests}), ...(theirs && {build: theirs})};
        lent = await exchange.given(edition, along);
        if (socket !== ws) return;
        // What has begun before the line broke goes on.
        const sets = fetching ? [] : await lacking(found);
        if (socket !== ws) return;
        if (sets.length) {
          if (!await agree(sets, () => socket === ws)) return;
          notice('正在加入房间…');
          fetching = {sets};
        } else if (!fetching) target.build = build;
        settled = !fetching;
        if (type !== 'resume') chosen = settled;
        // The relay lets somebody in whose game data are still to come. For them there are only zeros.
        const base = fetching ? hello(ownBuild().slice(0, 2) + theirs.slice(2, 4) + ownBuild().slice(4, 12).padEnd(60, '0'), 1)
          : hello(build, catalog.fighters[0]);
        if (type === 'resume') send({...base, type, ticket: resume.ticket, ...(match?.rollback && {game: match.game})});
        else if (type === 'join') send({...base, type, code});
        else send({...base, type:'create', ...(guests.length && {guests}), config:{mode:0, map:defaultMap(0), difficulty:1, delay:3, auto:true, hp:500, bots:[], rollback:true}});
      } catch (err) {
        if (socket === ws) reset(err.message);
      }
    };
    ws.onopen = () => {
      if (socket !== ws) return;
      beat();
      if (type === 'join') send({v:1, type:'lookup', code});
      else join(aim);
    };
    ws.onmessage = event => {
      if (socket !== ws) return;
      lastMessage = Date.now();
      attempt(() => {
        const m = JSON.parse(event.data);
        if (m.type === 'found' && type === 'join' && busy && code === m.code) join(m, m);
        else receive(m);
      });
    };
    ws.onclose = () => {
      if (socket !== ws) return;
      if (leaving) reset(farewell ?? '连接已关闭，席位会在断线后自动释放');
      else reconnect();
    };
    heartbeat = setInterval(() => {
      if (Date.now() - lastMessage > 9000) return reconnect();
      beat();
      keepUp();
      showLeft();
      showFetching();
    }, 500);
  }
  // For a page that is not hidden and is not drawn either, or the last frames would never be played.
  function keepUp() {
    if (adrift || gone.size) label();
    attempt(play);
  }
  function enter(type) {
    if (busy || room) return;
    const edition = byId('net-edition').value, along = byId('netGuests').checked ? game.guestsFor(edition) : [];
    name = byId('netName').value.trim();
    code = byId('netCode').value.trim();
    server = byId('netServer').value.trim() || address;
    if (!name) return notice('请输入昵称', true);
    if (type === 'join' && !/^\d{6}$/.test(code)) return notice('请输入 6 位房间号', true);
    store('name', name);
    busy = true;
    if (!astray) before = {edition: game.getEdition(), guests: game.getGuests()};
    lock(true);
    game.unlockAudio();
    notice('正在连接联机服务…');
    render();
    connect(type, {edition, guests: along});
  }
  toggle.onclick = window.__lf2OpenOnline = () => {
    if (!game.isReady()) return;
    if (!room && !busy) { notice(); home(); }
    show();
  };
  byId('netClose').onclick = hide;
  const clearForControl = event => {
    if (event.target !== canvas) clearInput();
  };
  document.addEventListener('focusin', clearForControl);
  modal.onclose = () => { clearInput(); canvas.focus(); };
  window.addEventListener('blur', clearInput);
  document.addEventListener('visibilitychange', () => { clearInput(); attempt(pace); });
  Module.beforeFrame = time => attempt(() => play(time));
  window.addEventListener('pagehide', () => {
    // This page cannot come back to a rollback match, so the others need not wait for it. Its result still counts.
    if (match?.rollback && rev >= 5 && !over && !finished) {
      finished = true;
      tell('abort', {away: true}); // An older relay leaves `away` out and calls the match cancelled.
    }
    disconnect();
  });
  window.addEventListener('pageshow', e => { if (e.persisted && resume) reconnect(); });
  return {
    localSlot: () => match?.slot,
    ready() {
      toggle.disabled = false;
      try { resume = JSON.parse(read('resume','null')); } catch {}
      if (!resume) return;
      busy = true;
      before = {edition: game.getEdition(), guests: game.getGuests()};
      lock(true);
      notice('正在恢复联机房间…');
      render();
      show();
      connect('resume', resume);
    },
    // All files of the edition have come. If some were from others, this page can pass them on.
    filesHere() {
      lookNear();
      showLeft();
      if (room && lent.length && !fetching && exchange.reachable()) send({type: 'share', share: exchange.share()});
    },
  };
};
