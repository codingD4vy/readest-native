# A made-up site to try the browser with: python3 browser/try.py, then open http://127.0.0.1:8123/auto.
import http.server,glob,io,zipfile
def epub():
    b=io.BytesIO(); z=zipfile.ZipFile(b,'w')
    z.writestr('mimetype','application/epub+zip')
    z.writestr('META-INF/container.xml','<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="c.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
    z.writestr('c.opf','<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="i"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="i">made-up-1</dc:identifier><dc:title>Made Up Download</dc:title><dc:language>en</dc:language></metadata><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>')
    z.writestr('a.xhtml','<html xmlns="http://www.w3.org/1999/xhtml"><head><title>a</title></head><body><p>Hello</p></body></html>')
    z.close(); return b.getvalue()
o=io.BytesIO(); z=zipfile.ZipFile(o,'w'); z.writestr('Made Up/Made Up.epub',epub()); z.writestr('Made Up/desc.txt','no'); z.close()
P='<p>'+'This is a long and quite made up paragraph of an article, with commas, that says very little about anything at all. '*6+'</p>'
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(s):
        h={'Content-Type':'text/html; charset=utf-8'}
        if s.path.startswith('/js'): b=b"<title>Scripted</title><div id=x></div><script>setTimeout(()=>{x.innerHTML='<p>Filled by a script. '+'word '.repeat(500)+document.cookie},1500)</script>"
        elif s.path=='/book': b=o.getvalue(); h={'Content-Type':'application/zip','Content-Disposition':'attachment; filename="Made Up.zip"'}
        else:
            auto="<script>setTimeout(()=>{location.href='/book'},1500);setTimeout(()=>{location.href='https://readest-browser.invalid/capture'},7000)</script>" if s.path.startswith('/auto') else ''
            b=('<html><head><title>A Made Up Article</title></head><body><article><h1>A Made Up Article</h1>'+P*4+'</article><a href=/book>Get</a>'+auto).encode(); h['Set-Cookie']='who=me'
        s.send_response(200); [s.send_header(*x) for x in h.items()]; s.send_header('Content-Length',str(len(b))); s.end_headers(); s.wfile.write(b)
http.server.ThreadingHTTPServer(('127.0.0.1',8123),H).serve_forever()
