// SPDX-License-Identifier: GPL-3.0-or-later
// node tests/Live.cjs <tinymist.exe> [vez-pdf.exe] (Node 22+). Never write into a user project.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { pathToFileURL } = require("node:url");
const { spawn, execFileSync } = require("node:child_process");
const { setTimeout: delay } = require("node:timers/promises");

const root = fs.mkdtempSync(path.join(os.tmpdir(), "zed-typst-live-"));
const main = path.join(root, "main.typ");
const chapter = path.join(root, "章.typ");
const saved = path.join(root, "手元のコピー.pdf");
const uri = pathToFileURL(chapter).href;
const source = color => 'Alpha preview\n\n#rect(width: 50pt, height: 25pt, fill: rgb("' + color + '"))';
const original = source("ef2626");
fs.writeFileSync(main, 'First page #link("https://example.com/")[Reference] <reference-link>\n#pagebreak()\n#include "章.typ"');
fs.writeFileSync(chapter, original);

const server = spawn(path.resolve(process.argv[2]), ["lsp"], { cwd: root, windowsHide: true });
const closed = new Promise(resolve => server.once("close", resolve));
server.stderr.resume();
const pending = new Map();
const positions = [];
const diagnostics = new Map();
const statuses = [];
let bytes = Buffer.alloc(0), serial = 0, socket;
function send(msg) {
    const body = Buffer.from(JSON.stringify({jsonrpc: "2.0", ...msg}));
    server.stdin.write("Content-Length: " + body.length + "\r\n\r\n");
    server.stdin.write(body);
}
function request(method, params) {
    const id = ++serial;
    return new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(Error("Timeout " + method)), 20000);
        pending.set(id, msg => {
            clearTimeout(timer);
            pending.delete(id);
            if (msg.error) reject(Error(msg.error.message));
            else resolve(msg.result);
        });
        send({id, method, params});
    });
}
server.stdout.on("data", chunk => {
    bytes = Buffer.concat([bytes,chunk]);
    for (;;) {
        const start = bytes.indexOf("\r\n\r\n");
        if (start < 0) return;
        const end = start + 4 + Number(/Content-Length:\s*(\d+)/i.exec(bytes.subarray(0,start).toString())[1]);
        if (bytes.length < end) return;
        const msg = JSON.parse(bytes.subarray(start+4,end));
        bytes = bytes.subarray(end);
        if(msg.method==="tinymist/compileStatus") statuses.push(msg.params);
        if (msg.method === "textDocument/publishDiagnostics") {
            diagnostics.set(decodeURIComponent(msg.params.uri).toLowerCase(), msg.params.diagnostics);
        } else if (msg.method === "window/showDocument") {
            positions.push(msg.params);
            send({id:msg.id, result:{success:true}});
        } else if (msg.method && msg.id != null) send({id:msg.id, result:null});
        else if (!msg.method) pending.get(msg.id)?.(msg);
    }
});

const command = (command, ...args) => request("workspace/executeCommand", {command, arguments:args});
async function checkPdf(previousPdf) {
    const result = await command("tinymist.exportPdf", main, {}, {write:false});
    const pdf = Buffer.from(result.data, "base64");
    assert.equal(pdf.subarray(0,5).toString(), "%PDF-");
    assert.ok(!fs.existsSync(path.join(root, "main.pdf")));
    if (!process.argv[3]) return;
    const run = (args, input) => execFileSync(process.argv[3], args, {input, maxBuffer:4*1024*1024, windowsHide:true, timeout:15000, stdio:"pipe"});
    function pack(bytes) {
        const size = Buffer.alloc(4);
        size.writeUInt32LE(bytes.length);
        return Buffer.concat([size, bytes]);
    }
    function frame(file, page, width, data) {
        const [out] = frames(file, [Buffer.concat([packet(false,page,width), data || Buffer.alloc(0)])]);
        const end = 4 + out.readUInt32LE();
        const [count,w,h,glyphs,links] = JSON.parse(out.subarray(4,end).toString());
        assert.equal(count, 2);
        assert.equal(out.length-end, width*Math.ceil(width*h/w)*4);
        assert.ok(glyphs.length);
        return {text:glyphs.map(g=>String.fromCodePoint(g[0])).join(""), links};
    }
    const first = frame("-",0,0,pack(pdf));
    assert.ok(first.links.some(l=>l[4] === "https://example.com/"));
    fs.writeFileSync(saved, pdf);
    const second = frame(saved,1,256);
    assert.match(second.text,/Alpha/);
    const report = (file, kind) => {
        const output = run(["pdf-report", file, kind], Buffer.alloc(0)).toString("utf8");
        assert.equal(output.split("\n").length, 2);
        return JSON.parse(output);
    };
    const rendered = first.text + "\n" + second.text;
    assert.deepEqual(report(saved,"stats"), {
        pages: 2, characters: Array.from(rendered.replace(/\s/g,"")).length,
        words: rendered.match(/[\p{L}\p{Nd}]+/gu).length,
    });
    assert.deepEqual(report(saved,"inspect"),{pages:2,bookmarks:[]});
    assert.throws(()=>report("relative.pdf","inspect"));
    assert.throws(()=>report(saved,"invalid"));
    const outline = path.join(root,"outline.typ");
    const oversized = path.join(root,"oversized.typ");
    const reportPath = path.join(root,"report.pdf");
    try {
        fs.writeFileSync(outline, "= 開始\n== Section A\n#pagebreak()\n= Results\n");
        const result = await command("tinymist.exportPdf",outline,{}, {write:false});
        fs.writeFileSync(reportPath,Buffer.from(result.data,"base64"));
        const expected = {pages:2,bookmarks:[
            {title:"開始",page:1},{title:"Section A",page:1},{title:"Results",page:2}
        ]};
        assert.deepEqual(report(reportPath,"inspect"),expected);
        const {issues,...layout} = report(reportPath,"layout");
        assert.deepEqual(layout,expected);
        assert.ok(Array.isArray(issues));
        const checked = report(reportPath,"manuscript");
        assert.equal(checked.pages,2);
        assert.equal(checked.pageSizes.length,2);
        assert.ok(checked.pageSizes.flat().every(v => v > 0));
        assert.ok(checked.issues.every(hit => hit.bounds.length === 4 && hit.code.startsWith("VEZ_")));
        fs.writeFileSync(oversized, "= " + "A".repeat(1200));
        const large = await command("tinymist.exportPdf",oversized,{}, {write:false});
        fs.writeFileSync(reportPath,Buffer.from(large.data,"base64"));
        assert.throws(()=>report(reportPath,"inspect"),
            err => err.status !== 0 && err.stdout.length === 0 && /oversized bookmark/.test(err.stderr));
        console.log("PASS PDF reports, Unicode bookmarks and rendered statistics");
    } finally {
        for (const file of [outline,oversized,reportPath]) if (fs.existsSync(file)) fs.unlinkSync(file);
    }
    const hits = JSON.parse(frames(saved,[packet(true,0,0,null,"alpha")])[0]);
    assert.equal(hits.length,1);
    assert.equal(hits[0][0],1);
    assert.equal(second.text.slice(hits[0][1],hits[0][2]), "Alpha");
    // The reader's filtered glyph indices must survive a real PDFium
    // save/reopen cycle. Remove just this owner's marks on the second pass.
    const marked = path.join(root, "注釈.pdf");
    const clean = path.join(root, "再保存.pdf");
    const annotate = (input, output, marks) => run(["pdf-annotate", input, output],
        Buffer.from(JSON.stringify({owner:"a".repeat(32),previous:[1],marks})));
    const mark = [[1,hits[0][1],hits[0][2],"日本語の注釈 🧪"]];
    annotate(saved, marked, mark);
    assert.deepEqual(fs.readFileSync(saved),pdf);
    assert.equal(frame(marked,1,0).text,second.text);
    assert.throws(() => annotate(marked,saved,mark));
    assert.deepEqual(fs.readFileSync(saved),pdf);
    annotate(marked,clean,[]);
    assert.equal(frame(clean,1,0).text,second.text);
    assert.throws(() => annotate(saved,path.join(root,"out-of-range.pdf"),[[1,90000,91000,"bad"]]));
    console.log("PASS PDF highlight save, verification, removal and source protection");
    const lookup = query => JSON.parse(frames("-",[packet(true,0,0,pdf,query)])[0]);
    const live = lookup("alpha");
    assert.equal(live.length,1);
    assert.deepEqual(live[0].slice(0,5),hits[0].slice(0,5));
    assert.ok(live[0][5][2]>live[0][5][0] && live[0][5][3]>live[0][5][1]);
    assert.deepEqual(lookup("not on any page"),[]);
    const unsaved = lookup("UnsavedBeta");
    assert.equal(unsaved.length,1);
    assert.equal(unsaved[0][0],1);
    // A broken pipe must not silently turn "alphabet" into a hit for "alpha".
    const truncated = pack(Buffer.from("alphabet")).subarray(0, 4 + 5);
    assert.throws(() => run(["pdf-worker",saved],Buffer.concat([Buffer.from([1]),Buffer.alloc(8),truncated])),
        err => Number.isInteger(err.status) && err.status !== 0);
    // A single worker must preserve message boundaries and
    // use the current document for every request. Compare with one-shot output.
    function packet(search, page, width, document, query) {
        const head = Buffer.alloc(9);
        head[0] = Number(search);
        head.writeUInt32LE(page,1);
        head.writeUInt32LE(width,5);
        return Buffer.concat([head, ...(document ? [pack(document)] : []),
            ...(search === true ? [pack(Buffer.from(query))] : [])]);
    }
    function frames(file, requests) {
        const result = run(["pdf-worker",file],Buffer.concat(requests));
        const replies = [];
        let at = 0;
        while (at < result.length) {
            const length = result.readUInt32LE(at);
            at += 4;
            assert.ok(length > 0 && length <= result.length-at);
            replies.push(result.subarray(at,at+length));
            at += length;
        }
        assert.equal(replies.length, requests.length);
        return replies;
    }
    const replies = frames(path.toNamespacedPath(saved), [packet(false,1,256),packet(true,0,0,null,"alpha"),packet(false,0,0)]);
    assert.deepEqual(replies[0],frames(saved,[packet(false,1,256)])[0]);
    assert.deepEqual(JSON.parse(replies[1]),hits);
    assert.deepEqual(replies[2],frames(saved,[packet(false,0,0)])[0]);
    // Dark preview requests the image bounds but leaves the PDF and pixels intact.
    const [dark] = frames(saved, [packet(3,1,256)]);
    const darkEnd = 4 + dark.readUInt32LE(0);
    const normalEnd = 4 + replies[0].readUInt32LE(0);
    const info = JSON.parse(dark.subarray(4,darkEnd));
    assert.deepEqual(info.slice(0,5), JSON.parse(replies[0].subarray(4,normalEnd)));
    assert.deepEqual(info[5], []);
    assert.deepEqual(dark.subarray(darkEnd), replies[0].subarray(normalEnd));
    // A windowed request must match the exact rows, including content
    // crossing the cut. Links and text remain in whole-page coordinates.
    function band(kind, page, width, start, end) {
        const range = Buffer.alloc(8);
        range.writeUInt32LE(start); range.writeUInt32LE(end, 4);
        return Buffer.concat([packet(kind, page, width), range]);
    }
    for (const page of [0,1]) {
        const width=384, stride=width*4;
        const [whole, top, cached, bottom] = frames(saved, [
            packet(3,page,width), band(4,page,width,0,256), band(4,page,width,256,16384),
            band(5,page,width,256,16384)]);
        const split=b=>[JSON.parse(b.subarray(4,4+b.readUInt32LE(0))),b.subarray(4+b.readUInt32LE(0))];
        const [fullMeta, pixels]=split(whole);
        const [firstMeta, a]=split(top), [lastMeta, b]=split(bottom);
        assert.deepEqual(firstMeta.slice(0,5),fullMeta.slice(0,5));
        assert.deepEqual(lastMeta.slice(0,6),fullMeta);
        assert.deepEqual(split(cached)[0].slice(0,5),fullMeta.slice(0,5));
        assert.ok(split(cached)[1].equals(b),"cached strip changed the pixels");
        assert.deepEqual(split(cached)[0].slice(6),lastMeta.slice(6));
        assert.equal(a.length,256*stride);
        assert.deepEqual(lastMeta.slice(6),[pixels.length/stride,256]);
        assert.ok(Buffer.concat([a,b]).equals(pixels),"PDF strips differ from full page");
    }
    assert.throws(()=>frames(saved,[band(4,0,256,512,256)]));
    assert.deepEqual(JSON.parse(frames("-",[packet(2,0,0,pdf)])[0]),[]);
    // Query after a previous SVG export, including a chapter with unsaved changes.
    const query = path.join(root, ".zt-test.tmp");
    const photo = path.join(root, "image.png");
    fs.writeFileSync(photo, Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGN4aCIBAAMnAS6wVi8zAAAAAElFTkSuQmCC", "base64"));
    fs.writeFileSync(query, `#set page(numbering: "1")
#include "./章.typ"
See @chart
#pagebreak()
#box(width:0pt)[]
#pagebreak()
#figure(rect(fill: blue, width: 50pt, height: 25pt), caption: [Test]) <chart>
#image("image.png",width:20pt)
#context [#metadata(query(selector(figure).or(heading, math.equation.where(block:true))).map(it => {
  let pos = it.location().position()
  (repr(it.at("label", default:none)), pos.page, pos.x.pt(), pos.y.pt())
})) <zt-locations>]`);
    try {
        const result = await command("tinymist.exportQuery",query,
            {selector:"<zt-locations>", format:"json", field:"value"}, {write:false});
        const [[spot]] = JSON.parse(Buffer.from(result.data,"base64"));
        assert.deepEqual(spot.slice(0,2),["<chart>",3]);
        assert.ok(spot[2] > 0 && spot[3] > 0);
        const test = await command("tinymist.exportPdf",query,{}, {write:false});
        const bytes = Buffer.from(test.data,"base64");
        const blank = frames("-",[packet(2,0,0,bytes),packet(true,0,0,bytes,"UnsavedBeta")]);
        assert.equal(JSON.parse(blank[1]).length,1);
        assert.deepEqual(JSON.parse(blank[0]),[[2,"possibly blank"]]);
        fs.writeFileSync(reportPath,bytes);
        assert.deepEqual(report(reportPath,"layout").issues,JSON.parse(blank[0]));
        const [preview] = frames("-", [packet(3,2,256,bytes)]);
        const boxes = JSON.parse(preview.subarray(4,4+preview.readUInt32LE(0)))[5];
        assert.equal(boxes.length,1);
        const [[left,top,right,bottom]] = boxes;
        assert.ok(Math.abs(right-left-20)<0.1 && Math.abs(bottom-top-20)<0.1);
        console.log("PASS reference location and blank body with page number");
    } finally {
        fs.unlinkSync(query);
        fs.unlinkSync(photo);
        if (fs.existsSync(reportPath)) fs.unlinkSync(reportPath);
    }
    const edited = previousPdf;
    const selected = frames("-",[packet(true,0,0,pdf,"alpha"),packet(false,1,0,edited),
        packet(true,0,0,edited,"UnsavedBeta")]);
    assert.deepEqual(JSON.parse(selected[0]),live);
    assert.deepEqual(selected[1],frames("-",[packet(false,1,0,edited)])[0]);
    assert.deepEqual(JSON.parse(selected[2]),[]);
    for (const broken of [Buffer.from([2]),packet(false,0,0,pdf).subarray(0,-3),
        packet(true,0,0,pdf,"alpha").subarray(0,-1)]) {
        assert.throws(()=>run(["pdf-worker","-"],broken),
            err=>Number.isInteger(err.status) && err.status!==0);
    }
    assert.deepEqual(fs.readFileSync(saved),pdf);
    console.log("PASS in-memory PDF, links, rendered page, text and search offsets");
}
async function until(check, name) {
    for (let i=0; i<400; i++) {
        if (check()) return;
        await delay(25);
    }
    throw Error("Missing " + name);
}

async function debugDocument(){
    const debug=spawn(path.resolve(process.argv[2]),["dap"],{cwd:root,windowsHide:true});
    const closed=new Promise(resolve=>debug.once("close",resolve));
    debug.stderr.resume();
    let seq=0,input=Buffer.alloc(0);
    function send(command,args=null){
        const packet=Buffer.from(JSON.stringify({type:"request",command,seq:++seq,arguments:args}));
        debug.stdin.write("Content-Length: "+packet.length+"\r\n\r\n");
        debug.stdin.write(packet);
    }
    const replies=[];
    debug.stdout.on("data",part=>{
        input=Buffer.concat([input,part]);
        for(;;){
            const at=input.indexOf("\r\n\r\n");
            if(at<0)return;
            const end=at+4+Number(/Content-Length: *(\d+)/i.exec(input.subarray(0,at).toString())[1]);
            if(input.length<end)return;
            replies.push(JSON.parse(input.subarray(at+4,end)));
            input=input.subarray(end);
        }
    });
    async function ok(command){
        await until(()=>replies.some(r=>r.command===command),command);
        const r=replies.find(r=>r.command===command);
        assert.equal(r.success,true,r.message);
        return r.body;
    }
    try{
        send("initialize",{adapterID:"Tinymist",pathFormat:"path",linesStartAt1:true,columnsStartAt1:true});
        await ok("initialize");
        send("launch",{program:main,root,stopOnEntry:true});
        await until(()=>replies.some(r=>r.event==="initialized"),"debug initialized");
        send("configurationDone");
        await ok("configurationDone");await ok("launch");
        await until(()=>replies.some(r=>r.event==="stopped"),"stop on entry");
        send("threads");
        const {threads}=await ok("threads");
        send("stackTrace",{threadId:threads[0].id});
        const {stackFrames}=await ok("stackTrace");
        assert.ok(stackFrames[0].line>0);
        console.log("PASS Tinymist debugger launch, stop, threads and stack");
    }finally{debug.kill();await closed;}
}

async function run() {
    await debugDocument();
    const folder = {uri:pathToFileURL(root).href, name:"test"};
    await request("initialize", {processId:process.pid, rootUri:folder.uri,
        initializationOptions:{compileStatus:"enable"}, capabilities:{window:{showDocument:{support:true}}}, workspaceFolders:[folder]});
    send({method:"initialized", params:{}});
    for (const file of [main, chapter]) {
        send({method:"textDocument/didOpen", params:{textDocument:{uri:pathToFileURL(file).href,
            version:1, languageId:"typst", text:fs.readFileSync(file,"utf8")}}});
    }
    const id = "native-regression";
    const start = await command("tinymist.doStartPreview", ["--task-id", id, "--data-plane-host",
        "127.0.0.1:0", "--partial-rendering", "true", "--preview-mode", "document", "--refresh-style", "on-type", main]);
    let frame = 0, jump;
    socket = new WebSocket("ws://127.0.0.1:" + start.dataPlanePort + "/");
    socket.binaryType = "arraybuffer";
    socket.onopen = () => socket.send("current");
    socket.onmessage = event => {
        const prefix = Buffer.from(event.data).subarray(0,100).toString();
        if (/^(diff-v1|new),/.test(prefix)) frame++;
        if (prefix.startsWith("jump,")) jump = prefix.slice(5).split(" ").map(Number);
    };
    await until(() => frame > 0, "first frame");
    async function checkPage(...colors) {
        const result = await command("tinymist.exportSvg", main, {pages:["2"]}, {write:false});
        assert.equal(result.total_pages,2);
        assert.equal(result.items.length,1);
        assert.equal(result.items[0].page,1);
        const svg = Buffer.from(result.items[0].data, "base64").toString().toLowerCase();
        for (const color of colors) assert.ok(svg.includes(color), "Missing color " + color);
        assert.ok(!fs.existsSync(path.join(root,"main.svg")));
    }
    await checkPage("ef2626");
    await until(()=>statuses.some(s=>s.status==="compileSuccess"&&s.wordsCount?.chars>0&&s.pageCount===2),"Tinymist word count");
    const fonts=await command("tinymist.getDocumentMetrics",main);
    assert.ok(fonts.fontInfo.some(f=>f.family));
    const families = await command("tinymist.getResources", "/fonts");
    assert.ok(families.families.some(f=>typeof f.name==="string" && f.name));
    const symbols = await command("tinymist.getResources", "/symbols");
    assert.ok(symbols.symbols.some(s=>s.id==="sym.alpha" && s.value==="α"));
    const labels = await command("tinymist.getWorkspaceLabels");
    assert.ok(labels.some(r=>r.name.replace(/[<>]/g,"")==="reference-link"));
    const png = await command("tinymist.exportPng",main,{ppi:48},{write:false});
    assert.equal(png.items.length,2);
    for(const page of png.items) assert.equal(Buffer.from(page.data,"base64").subarray(1,4).toString(),"PNG");
    console.log("PASS Tinymist fonts, symbols, labels and multi-page PNG in memory");
    for (const fmt of ["Text","Markdown","TeX","Html"]){
        const output=await command("tinymist.export"+fmt,main,{},{write:false});
        assert.ok(output.data,fmt);
    }
    console.log("PASS rendered counts, used fonts and export formats");
    const previous = frame;
    send({method:"textDocument/didChange",params:{textDocument:{uri,version:2},
        contentChanges:[{text:source("243af2")}]}});
    await until(() => frame > previous, "unsaved update");
    await checkPage("243af2");
    const previousPdf = process.argv[3] && Buffer.from(
        (await command("tinymist.exportPdf",main,{},{write:false})).data,"base64");
    const priorSearch = frame;
    send({method:"textDocument/didChange",params:{textDocument:{uri,version:3},
        contentChanges:[{text:source("243af2")+"\n\nUnsavedBeta"}]}});
    await until(() => frame>priorSearch,"unsaved search input");
    await checkPdf(previousPdf);
    assert.equal(fs.readFileSync(chapter,"utf8"),original);

    // Wait for a new frame for each edit, then export the visible page once.
    // Both main and included files must still reflect their unsaved changes.
    const originalMain = fs.readFileSync(main, "utf8");
    for (const [version, color] of [[2, "af4201"], [3, "02a4d9"]]) {
        const prior = frame;
        send({method:"textDocument/didChange", params:{
            textDocument:{uri:pathToFileURL(main).href, version},
            contentChanges:[{text:originalMain + "\n\n" + source(color)}]
        }});
        await until(() => frame > prior, "main document update");
        await checkPage(color, "243af2");
    }
    assert.equal(fs.readFileSync(main, "utf8"), originalMain);
    await command("tinymist.scrollPreview",id,{event:"panelScrollTo",filepath:chapter,line:0,character:2});
    await until(() => jump, "source location");
    assert.equal(jump[0],2);
    socket.send("src-point " + JSON.stringify({page_no:jump[0],x:jump[1]+3,y:jump[2]-4}));
    await until(() => positions.length, "reverse jump");
    const last = positions.at(-1);
    assert.equal(decodeURIComponent(last.uri).toLowerCase(),decodeURIComponent(uri).toLowerCase());
    assert.equal(last.selection.start.line,0);
    assert.ok(last.takeFocus);
    // "Alpha preview" also occurs in the main file, on the same page.
    // A second point must resolve to the other file and row.
    jump = null;
    positions.length = 0;
    await command("tinymist.scrollPreview",id,{event:"panelScrollTo",filepath:main,line:4,character:2});
    await until(() => jump, "second source location");
    socket.send("src-point " + JSON.stringify({page_no:jump[0],x:jump[1]+3,y:jump[2]-4}));
    await until(() => positions.length, "reverse jump to duplicate text");
    const other = positions.at(-1);
    assert.equal(decodeURIComponent(other.uri).toLowerCase(),decodeURIComponent(pathToFileURL(main).href).toLowerCase());
    assert.equal(other.selection.start.line,4);
    // Simulate an author typing in an included chapter at the end of a
    // paper. A stale SVG or stale jump into the old layout is a regression.
    const longMain = '#set page(paper:"a4")\n#for i in range(39) { [Page #i]; pagebreak() }\n#include "章.typ"';
    const beforeLayout = frame;
    send({method:"textDocument/didChange", params:{
        textDocument:{uri:pathToFileURL(main).href, version:4},
        contentChanges:[{text:longMain}]
    }});
    await until(() => frame > beforeLayout, "long manuscript");
    async function lastPage(color) {
        const result = await command("tinymist.exportSvg",main,{pages:["40"]},{write:false});
        assert.equal(result.total_pages,40);
        assert.equal(result.items.length,1);
        assert.equal(result.items[0].page,39);
        assert.ok(Buffer.from(result.items[0].data,"base64").toString().toLowerCase().includes(color));
    }
    await lastPage("243af2");
    for (const [version, color] of [[4,"c34567"], [5,"2155b0"]]) {
        const beforeEdit = frame;
        send({method:"textDocument/didChange",params:{textDocument:{uri,version},
            contentChanges:[{text:source(color)+"\n\nColumn 地図 P₂ $x^2$"}]}});
        await until(() => frame > beforeEdit, "unsaved edit on page 40");
        await lastPage(color);
    }
    jump = null;
    await command("tinymist.scrollPreview",id,{event:"panelScrollTo",filepath:chapter,line:4,character:2});
    await until(() => jump, "cursor on page 40");
    assert.equal(jump[0],40);
    assert.ok(jump.slice(1,3).every(v => Number.isFinite(v) && v>0));
    assert.equal(fs.readFileSync(chapter,"utf8"),original);
    assert.equal(fs.readFileSync(main,"utf8"),originalMain);
    console.log("PASS 40-page reflow, Japanese chapter, math and unsaved edits");
    send({method:"textDocument/didChange",params:{textDocument:{uri,version:6},
        contentChanges:[{text:'#panic("invalid chapter")'}]}});
    // An export after an invalid edit must not silently return the last good PDF.
    await assert.rejects(command("tinymist.exportPdf",main,{},{write:false}), /invalid chapter|not available for export/i);
    assert.equal(fs.readFileSync(chapter,"utf8"),original);
    console.log("PASS Live export rejects an invalid unsaved chapter");
    const key = decodeURIComponent(uri).toLowerCase();
    const broken = "日本語🚀 $y=3αB^2$";
    const edit = (version,text) => send({method:"textDocument/didChange",
        params:{textDocument:{uri,version},contentChanges:[{text}]}});
    // Export replies and pushed diagnostics travel independently. Wait
    // for the previous revision before replacing its error with another.
    await until(()=>diagnostics.get(key)?.some(d=>d.message.includes("invalid chapter")),
        "diagnostic for the preceding invalid chapter");
    edit(7, "First line\n"+broken);
    const issue = () => diagnostics.get(key)?.find(d=>d.message.includes("αB"));
    await until(issue, "exact position for undefined math variable in included chapter");
    assert.deepEqual(issue().range, {
        start:{line:1, character:broken.indexOf("αB")},
        end:{line:1, character:broken.indexOf("αB")+2}
    });
    await assert.rejects(command("tinymist.exportSvg",main,{pages:["40"]},{write:false}),
        /αB|not available for export/i);
    const lastGood = frame;
    edit(8,source("48ca72")+"\n\n"+broken.replace("αB","α B"));
    await until(()=>diagnostics.get(key)?.length===0 && frame > lastGood, "Live recovers after correction");
    await lastPage("48ca72");
    assert.equal(fs.readFileSync(chapter,"utf8"),original);
    console.log("PASS exact diagnostic range and in-place recovery on page 40");
    // A mixed-script mathematical paragraph after 39 page breaks. LSP
    // ranges are UTF-16, whereas panelScrollTo expects a character count.
    const prefix = "星空🌠の観測 $x^2 + y^2$ ";
    const tail = "North";
    const text = prefix + tail;
    const changed = frame;
    edit(9,source("4d2e67")+"\n\n"+text+'\n\n#table(columns:2, [東], [1.50], [西], [1.50])');
    await until(() => frame > changed, "equation and repeated cells in last chapter");
    await lastPage("4d2e67");
    positions.length=0;
    jump=null;
    await command("tinymist.scrollPreview",id,{event:"panelScrollTo",filepath:chapter,line:4,character:[...prefix].length});
    await until(() => jump, "after emoji and math on page 40");
    assert.equal(jump[0],40);
    // Tinymist's raw span includes the leading space. Probe the ink of
    // the first capital, not the space (the Rust tests check both).
    socket.send("src-point "+JSON.stringify({page_no:40,x:jump[1]+6,y:jump[2]-3}));
    await until(() => positions.length, "after equation reverse jump");
    const hit=positions.at(-1);
    assert.equal(decodeURIComponent(hit.uri).toLowerCase(),decodeURIComponent(uri).toLowerCase());
    assert.equal(hit.selection.start.line,4);
    assert.ok(hit.takeFocus);
    assert.equal(hit.selection.start.character,prefix.length);
    assert.equal(fs.readFileSync(chapter,"utf8"),original);
    console.log("PASS page 40 round trip after Japanese, emoji and math");
    await command("tinymist.doKillPreview",id);
    console.log("PASS native Live protocol, in-memory SVG, unsaved include and both jump directions");
    socket.close();
    const savedId="on-save-regression";
    const view=await command("tinymist.doStartPreview",["--task-id",savedId,"--data-plane-host","127.0.0.1:0",
        "--partial-rendering","true","--preview-mode","document","--refresh-style","on-save",main]);
    socket=new WebSocket("ws://127.0.0.1:"+view.dataPlanePort+"/");
    socket.binaryType="arraybuffer";
    let updates=0;
    socket.onopen=()=>socket.send("current");
    socket.onmessage=e=>{if(/^(new|diff-v1),/.test(Buffer.from(e.data).subarray(0,16).toString()))updates++;};
    await until(()=>updates>0,"first saved preview");
    await delay(350);
    const baseline=updates;
    const next=source("4612ff")+"\n\nChanged on save.";
    edit(10,next);
    await delay(420);
    assert.equal(updates,baseline,"unsaved change leaked to save-only view");
    fs.writeFileSync(chapter,next);
    send({method:"textDocument/didSave",params:{textDocument:{uri},text:next}});
    await until(()=>updates>baseline,"saved chapter refresh");
    await command("tinymist.doKillPreview",savedId);
    console.log("PASS save-only preview refresh");
}

run().catch(e => {console.error(e); process.exitCode=1;}).finally(async () => {
    socket?.close();
    if (server.exitCode === null) server.kill();
    await closed;
    const notes = ["注釈.pdf","再保存.pdf","out-of-range.pdf"].map(name => path.join(root,name));
    for (const file of [main,chapter,saved,...notes]) if (fs.existsSync(file)) fs.unlinkSync(file);
    fs.rmdirSync(root);
});
