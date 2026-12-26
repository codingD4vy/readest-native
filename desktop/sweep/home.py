# heavyhome.py DIR [BOOKS]: a library as large as a heavy reader's: books with covers, shelves of them, a long novel with
# thousands of highlights, a PDF, a comic, two years of statistics, thousands of looked-up words.
import json,os,random,shutil,sys,time,zipfile,io,hashlib
from PIL import Image,ImageDraw,ImageFilter
d=sys.argv[1]; N=int(sys.argv[2]) if len(sys.argv)>2 else 3000; shutil.rmtree(d,ignore_errors=True); os.makedirs(d+'/Books'); R=random.Random(7)
now=int(time.time()*1000); day=86400000
words=open('/usr/share/dict/words').read().split() if os.path.exists('/usr/share/dict/words') else [''.join(R.choice('bcdfglmnprst')+R.choice('aeiou') for _ in range(R.randint(1,4)))+R.choice(['','n','s','r']) for _ in range(6000)]
def text(n): 
    s=' '.join(R.choice(words) for _ in range(n)); return s[0].upper()+s[1:]
def sentence(): return text(R.randint(6,22))+'.'
def cover(i):
    c=tuple(R.randrange(40,220) for _ in range(3)); im=Image.new('RGB',(600,900),c); D=ImageDraw.Draw(im)
    for _ in range(60): x,y=R.randrange(600),R.randrange(900); D.ellipse((x,y,x+R.randrange(20,300),y+R.randrange(20,300)),fill=tuple(R.randrange(256) for _ in range(3)))
    b=io.BytesIO(); im.save(b,'JPEG',quality=85); return b.getvalue()
covers=[cover(i) for i in range(120)]
B=[]
def add(title,author,fmt='EPUB',file=None,config=None):
    h=hashlib.md5((title+author).encode()).hexdigest(); i=len(B); p=f'{d}/Books/{h}'; os.makedirs(p)
    b=dict(hash=h,format=fmt,title=title,author=author,createdAt=now-i*3*3600000,updatedAt=now-i*3600000,downloadedAt=now,tags=R.sample(['SciFi','Favorites','History','Work','Math','Poetry','Essays'],R.randrange(3)),metadata=dict(title=title,subject=R.sample(['Physics','Logic','Travel','Cooking','Art'],2),published=str(R.randrange(1900,2026)),publisher=text(2)),pageCount=R.randrange(80,900))
    if R.random()<.4: b['metadata'].update(series=f'{text(1)} Cycle' if R.random()<.2 else f'Series {R.randrange(60)}',seriesIndex=R.randrange(1,12))
    if R.random()<.5: b['groupName']=f'Shelf {R.randrange(30)}'+(f'/Part {R.randrange(6)}' if R.random()<.4 else '')
    if R.random()<.5: b['progress']=[R.randrange(1,300),300]
    if R.random()<.3: b['readingStatus']=R.choice(['finished','abandoned','unread'])
    open(f'{p}/cover.jpg','wb').write(R.choice(covers))
    if file: shutil.move(file,f'{p}/book.{fmt.lower()}')
    if config: json.dump(config,open(f'{p}/config.json','w'))
    B.append(b); return b
# The novel: 40 chapters of 150 paragraphs.
CH,PA=40,150; chapters=[[' '.join(sentence() for _ in range(R.randint(2,9))) for _ in range(PA)] for _ in range(CH)]
z=zipfile.ZipFile('/tmp/h.epub','w',zipfile.ZIP_DEFLATED); z.writestr('mimetype','application/epub+zip',zipfile.ZIP_STORED)
z.writestr('META-INF/container.xml','<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="c.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
z.writestr('c.opf','<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">heavy</dc:identifier><dc:title>A Long Novel</dc:title><dc:creator>Ann Author</dc:creator><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>'+''.join(f'<item id="c{k}" href="c{k}.xhtml" media-type="application/xhtml+xml"/>' for k in range(CH))+'</manifest><spine>'+''.join(f'<itemref idref="c{k}"/>' for k in range(CH))+'</spine></package>')
z.writestr('nav.xhtml','<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>n</title></head><body><nav epub:type="toc"><ol>'+''.join(f'<li><a href="c{k}.xhtml">Chapter {k+1}: {text(3)}</a><ol>'+''.join(f'<li><a href="c{k}.xhtml#p{j}">{text(4)}</a></li>' for j in range(0,PA,15))+'</ol></li>' for k in range(CH))+'</ol></nav></body></html>')
for k in range(CH): z.writestr(f'c{k}.xhtml',f'<html xmlns="http://www.w3.org/1999/xhtml"><head><title>{k}</title></head><body><h1>Chapter {k+1}</h1>'+''.join(f'<p id="p{j}">{p}</p>' for j,p in enumerate(chapters[k]))+'</body></html>')
z.close(); notes=[]
for i in range(3000):
    k,j=R.randrange(CH),R.randrange(PA); p=chapters[k][j]; a=R.randrange(0,len(p)//2); b=min(len(p),a+R.randrange(5,160)); t=now-R.randrange(400)*day
    notes.append(dict(id=f'n{i}',type='annotation' if i%12 else 'bookmark',cfi=f'epubcfi(/6/{2*(k+1)}!/4/{2*(j+2)},/1:{a},/1:{b})',text=p[a:b],style=R.choice(['highlight','underline','squiggly']),color=R.choice(['red','yellow','green','blue','violet']),note=sentence() if i%3==0 else '',createdAt=t,updatedAt=t))
novel=add('A Long Novel','Ann Author',file='/tmp/h.epub',config=dict(progress=[300,900],location='epubcfi(/6/20!/4/60/1:0)',updatedAt=now,booknotes=notes,viewSettings={}))
z=zipfile.ZipFile('/tmp/h.cbz','w')
for i in range(200):
    im=Image.open(io.BytesIO(covers[i%120])).resize((1600,2400)); D=ImageDraw.Draw(im); D.text((200,200),f'Page {i+1}',fill='white',font_size=200); b=io.BytesIO(); im.save(b,'JPEG',quality=80); z.writestr(f'{i:03d}.jpg',b.getvalue())
z.close(); comic=add('A Comic','Dan Drawer','CBZ','/tmp/h.cbz')
# A paper of 300 pages in two columns, with a chart on every fourth.
parts=[b'<< /Type /Catalog /Pages 2 0 R >>',None,b'<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >>']; pages=[]
for i in range(300):
    c=['BT /F 9 Tf 11 TL']
    for x in (50,310): c+=[f'1 0 0 1 {x} 760 Tm']+[f'({text(8)[:52]}) Tj T*' for _ in range(40 if i%4==0 else 62)]
    c+=['ET']
    if i%4==0:
        for k in range(1500): c.append(f'{R.random():.2f} {R.random():.2f} {R.random():.2f} rg {50+R.random()*500:.1f} {60+R.random()*230:.1f} 4 4 re f')
    b='\n'.join(c).encode(); parts.append(b'<< /Length %d >>\nstream\n'%len(b)+b+b'\nendstream'); parts.append(b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents %d 0 R /Resources << /Font << /F 3 0 R >> >> >>'%len(parts)); pages.append(len(parts))
parts[1]=b'<< /Type /Pages /Count %d /Kids [%s] >>'%(len(pages),b' '.join(b'%d 0 R'%n for n in pages))
out=b'%PDF-1.4\n'; at=[]
for i,b in enumerate(parts): at.append(len(out)); out+=b'%d 0 obj\n'%(i+1)+b+b'\nendobj\n'
x=len(out); out+=b'xref\n0 %d\n0000000000 65535 f \n'%(len(parts)+1)+b''.join(b'%010d 00000 n \n'%o for o in at)+b'trailer << /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF'%(len(parts)+1,x)
open('/tmp/h.pdf','wb').write(out); add('A Paper','Pat Print','PDF','/tmp/h.pdf')
odd=['吾輩は猫である','三体','Война и мир','Ἰλιάς','ألف ليلة وليلة','महाभारत','노인과 바다','ספר הזוהר','ປື້ມ','🚀 To the Moon','Ødegård’s Façade','ᚠᚢᚦᚨᚱᚲ']
for i in range(N): add(f'{odd[i//9%len(odd)]} {i}' if i%9==4 else text(R.randint(1,6)),f'{text(1)} {text(1)}')
json.dump(B,open(d+'/library.json','w'))
# Books open where the driver is.
json.dump(dict(openBookInNewWindow=False),open(d+'/settings.json','w'))
with open(d+'/statistics.jsonl','w') as f:
    for b in B[:400]: f.write(json.dumps({'book':[b['hash'],b['title'],b['author']]})+'\n')
    for i in range(20000): f.write(json.dumps({'read':[R.choice(B[:400])['hash'],[R.randrange(300),(now-R.randrange(730*day))//1000,R.randrange(5,240),300],[]]})+'\n')
V=[]
for i in range(6000):
    w=R.choice(words)+R.choice(words); t=now-R.randrange(400)*day; b=R.choice(B[:200]); s=R.choice(['none','none','learning','mastered'])
    V.append(dict(id=f'en:{w}{i}',lang=R.choice(['en','en','en','de','fr']),key=w+str(i),word=w+str(i),state=s,occurrences=[dict(sentence=f'{text(6)} {w}{i} {text(5)}.',at=t-j*day,bookHash=b['hash'],bookTitle=b['title'],bookAuthor=b['author']) for j in range(R.randint(1,5))],createdAt=t,modifiedAt=0 if s=='none' else t,deletedAt=None))
for v in V: v['id']=v['lang']+':'+v['key']
json.dump(dict(version=1,entries=V),open(d+'/vocabulary.json','w'))
print(novel['hash'],comic['hash'],len(B))
