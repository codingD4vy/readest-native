require 'json'
require 'tmpdir'
require 'fileutils'
include FileUtils
mkdir_p 'gallery'
# Public-domain titles, original demonstration covers. No live library.
books = [
 ['The Odyssey','Homer','16265b','f1bf51','f6ede0','sail'],
 ['Frankenstein','Mary Shelley','80ccc1','0f4546','fff0c6','bolt'],
 ['Jane Eyre','Charlotte Brontë','a12b36','e89574','ffedce','flower'],
 ['Moby-Dick','Herman Melville','12647b','f6e6bf','0a344e','whale'],
 ['Emma','Jane Austen','ffcf84','71183b','b82b45','flower'],
 ['Dracula','Bram Stoker','281c40','ee554d','fae9bd','moon'],
 ['The Time Machine','H. G. Wells','df552e','2a1b3b','ffe4a5','clock'],
 ['Walden','H. D. Thoreau','195347','fea94b','dcebb9','lake'],
 ['The Republic','Plato','f0dcc1','2e3b68','bf5539','column'],
 ['The Tempest','William Shakespeare','3a2963','ffcc94','e4676e','sail'],
 ['The Waves','Virginia Woolf','4ea7af','131f4d','ffe3a0','wave'],
 ['Northanger Abbey','Jane Austen','762f52','ffd198','ec7767','moon']
]
def cover(title,author,bg,ink,alt,kind)
  text = %w[Emma The\ Republic Frankenstein].include?(title) ? ink : alt
  art = %Q{<svg xmlns="http://www.w3.org/2000/svg" width="540" height="810" viewBox="0 0 540 810"><path fill="##{bg}" d="M0 0H540V810H0Z"/><g fill="##{ink}">}
  case kind
  when 'sail','wave','lake'
    art << '<circle cx="330" cy="355" r="122"/>'
    art << %Q{<path fill="##{alt}" d="M102 475L231 234V475Z M254 475V307L379 475Z M87 494H397L356 542H138Z"/>} if kind=='sail'
    art << %Q{<path fill="##{alt}" d="M0 480L118 325L246 468L402 383L540 496V566H0Z"/>} if kind=='lake'
    14.times do |i|
      y=490+i*16
      art << %Q{<path fill="##{bg}" stroke="##{alt}" stroke-width="5" d="M-30 #{y} q75 -48 150 0t150 0t150 0t150 0v40h-600Z"/>}
    end
  when 'bolt'
    24.times { |i| art << %Q{<circle cx="270" cy="439" r="#{48+9*i}" fill="none" stroke="##{ink}" stroke-width="4"/>} }
    art << %Q{<path fill="##{alt}" d="M367 186L138 470H267L187 719L422 398H293Z"/>}
  when 'flower'
    12.times { |i| art << %Q{<ellipse transform="rotate(#{30*i} 270 438)" cx="270" cy="329" rx="49" ry="112" fill="##{alt}" stroke="##{bg}" stroke-width="6"/>} }
    art << %Q{<circle cx="270" cy="438" r="78"/><circle cx="270" cy="438" r="45" fill="##{bg}"/>}
  when 'whale'
    art << '<path d="M-20 267 Q171 234 270 387 Q400 241 560 269 Q534 397 379 426 Q294 458 301 611 L249 611 Q257 458 161 426 Q10 397 -20 267Z"/>'
    9.times{|i| art << %Q{<path d="M0 #{567+i*16}h540" stroke="##{alt}" stroke-width="8"/>}}
  when 'moon'
    art << '<circle cx="270" cy="412" r="194"/>'
    art << %Q{<path fill="##{bg}" d="M0 645L120 471L160 575L234 362L300 550L410 403L540 623V720H0Z"/>}
    6.times{|i| art << %Q{<path fill="##{alt}" d="M#{60+i*67} #{520+(i%3)*48}l18 3l8 -11l-6 18l-11 7Z"/>}}
  when 'clock'
    25.times {|i| art << %Q{<ellipse transform="rotate(#{i*7} 270 440)" cx="270" cy="440" rx="219" ry="94" fill="none" stroke="##{ink}" stroke-width="5"/>} }
    art << %Q{<circle cx="270" cy="440" r="68" fill="##{alt}"/>}
  else
    art << %Q{<circle cx="354" cy="342" r="159" fill="##{alt}"/><path d="M50 313H426V349H50ZM72 364H404V396H72ZM40 638H432V676H40Z"/>}
    6.times{|i| art << %Q{<rect x="#{84+i*54}" y="412" width="35" height="212"/>}}
  end
  size = [90, (830.0/title.length).floor].min
  art << %Q{</g><g text-anchor="middle" fill="##{text}"><text x="270" y="148" font-size="#{size}" font-family="Liberation Serif" font-weight="bold">#{title}</text><text x="270" y="761" font-family="Lato" font-size="31" letter-spacing="3">#{author.upcase}</text></g></svg>}
end
def launch(name, settings, mods, file=nil, w=524, h=880)
  Dir.mktmpdir do |root|
    {'settings'=>{openBookInNewWindow:false,libraryAutoColumns:false,libraryColumns:3,isSideBarPinned:false,isSideBarVisible:false,defaultFontSize:22,overrideFont:true,themeMode:'light'}.merge(settings),'mods'=>{welcomed:true}.merge(mods),'windows'=>{main:[30,30,w,h,false],reader:[30,30,w,h,false]}}.each{|k,v| File.write("#{root}/#{k}.json",v.to_json)}
    yield root, nil
    pid=spawn({'READEST_NATIVE_HOME'=>root},'./app/readest-native',*Array(file))
    begin
      sleep 6
      id=`xdotool search --onlyvisible --name Readest`.lines.last.to_s.strip
      raise 'no reader window' unless id.match?(/^\d+$/)
      system("xdotool windowactivate --sync #{id} windowsize #{id} #{w} #{h} mousemove 1490 1050")
      sleep 2
      shot=lambda{|label| sleep 1; system("import -window #{id} -quality 94 gallery/#{name}-#{label}.webp") or raise 'capture'}
      yield id,shot
    ensure
      Process.kill('TERM',pid) rescue nil
      Process.wait(pid) rescue nil
    end
  end
end
# A sample illustrated edition of Poe’s public-domain poem.
mkdir_p 'edition/META-INF'
File.write('edition/mimetype','application/epub+zip')
File.write('edition/META-INF/container.xml','<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
File.write('edition/book.opf', <<~OPF)
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">poe-dream</dc:identifier><dc:title>A Dream Within a Dream</dc:title><dc:creator>Edgar Allan Poe</dc:creator><dc:language>en</dc:language></metadata>
<manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="sea" href="sea.png" media-type="image/png"/><item id="text" href="poem.xhtml" media-type="application/xhtml+xml"/></manifest>
<spine><itemref idref="text"/></spine></package>
OPF
File.write('edition/nav.xhtml','<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Contents</title></head><body><nav epub:type="toc"><ol><li><a href="poem.xhtml">A Dream Within a Dream</a></li></ol></nav></body></html>')
art=<<~SVG
<svg xmlns="http://www.w3.org/2000/svg" width="1040" height="624" viewBox="0 0 1040 624">
<defs><linearGradient id="sky" x2="0" y2="1"><stop stop-color="#f19069"/><stop offset="1" stop-color="#ffdc97"/></linearGradient></defs>
<rect width="1040" height="624" fill="url(#sky)"/><circle cx="618" cy="247" r="161" fill="#fff1bc"/>
<path fill="#bb6860" d="M0 138Q105 119 243 286L414 354H0ZM1040 234L946 253L744 339H1040Z"/>
<path fill="#703955" d="M0 221L90 249L137 297L310 358L0 380ZM1040 246L939 300L827 332L1040 340Z"/>
<path fill="#26717b" d="M0 321L1040 315V624H0Z"/>
<path fill="#163254" d="M0 245L88 300L130 361L258 417L0 450ZM1040 298L955 309L891 336L783 365L1040 351Z"/>
SVG
r=Random.new(10)
100.times do |n|
  x=620+r.rand(-100..100)
  y=r.rand(325..520)
  art<<%Q{<path stroke="#f9b774" stroke-width="#{r.rand(2..7)}" d="M#{x} #{y}h#{r.rand(6..75)}"/>}
end
%w[124866 0d3959 162744].each_with_index do |c,i|
  y=476+i*87
  art<<%Q{<path fill="##{c}" d="M0 #{y}Q210 #{y-99} 416 #{y-10}T809 #{y-10}T1140 #{y-30}V650H0Z"/>}
  20.times do
    art<<%Q{<path fill="none" stroke="#61b8b0" stroke-width="3" d="M#{r.rand(1010)} #{r.rand(0..70)+y-23}q32 -8 53 1"/>}
  end
end
art<<'<path fill="#10263f" d="M0 426L64 422L135 474L218 488L369 612L484 624H0ZM1039 420L1009 455L903 476L856 578L761 624H1040Z"/>'
[[188,124,1.2],[231,166,0.78],[342,108,0.62],[794,162,0.78],[864,92,0.54]].each do |x,y,size|
  art<<%Q{<path transform="translate(#{x} #{y}) scale(#{size})" fill="#31253c" d="M-54 -14Q-20 -16 0 3Q20 -18 46 -21Q16 -9 2 14Q-14 -4 -54 -14"/>}
end
File.write('sea.svg',art+'</svg>')
system('rsvg-convert sea.svg -o edition/sea.png') or raise
File.write('edition/poem.xhtml', <<~PAGE)
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>A Dream Within a Dream</title></head>
<body><img style="width:100%;display:block" src="sea.png" alt="Seabirds at sunset"/>
<h1 style="font-size:1.54em;text-align:center;margin:1em 0 0.2em">A Dream Within a Dream</h1>
<p style="text-align:center;font-size:0.8em;letter-spacing:0.15em">EDGAR ALLAN POE</p>
<p style="text-align:center;margin-top:1.6em;line-height:1.55">Take this kiss upon the brow!<br/>And, in parting from you now,<br/>Thus much let me avow—<br/>You are not wrong, who deem<br/>That my days have been a dream;<br/>Yet if hope has flown away<br/>In a night, or in a day,<br/>In a vision, or in none,<br/>Is it therefore the less gone?<br/>All that we see or seem<br/>Is but a dream within a dream.</p>
</body></html>
PAGE
system("cd edition && zip -q0 ../poem.epub mimetype && zip -qur ../poem.epub META-INF *.opf *.xhtml *.png") or raise
[['poem',{themeColor:'sunset',defaultFontSize:21},{material:true}],['evening',{themeColor:'nord',themeMode:'dark',defaultFontSize:21},{liquidGlass:true}]].each do |name,config,style|
  launch(name,config,style,File.expand_path('poem.epub')) do |id,shot|
    next unless shot
    shot.call('page')
    system('xdotool key Return')
    shot.call('controls')
    system("xdotool mousemove --window #{id} 150 838 click 1 mousemove 1490 1050")
    shot.call('palette')
    system('xdotool key Escape key ctrl+comma')
    shot.call('font')
  end
end
launch('quote',{themeColor:'nord',themeMode:'dark'},{liquidGlass:true},File.expand_path('core/tests/data/sample-alice.epub')) do |id,shot|
  next unless shot
  system('xdotool key --delay 900 alt+Right alt+Right')
  sleep 2
  system("xdotool mousemove --window #{id} 25 182 mousedown 1 sleep 0.2 mousemove --window #{id} 342 182 sleep 0.2 mouseup 1 mousemove 1490 1050")
  shot.call('quote')
  system('xdotool key ctrl+h')
  shot.call('highlight')
  system('xdotool key Escape key n')
  shot.call('notes')
end
