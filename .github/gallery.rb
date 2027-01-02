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
[['shelf',{libraryThemeMode:'dark'}, {liquidGlass:true}],['material',{libraryThemeMode:'light'},{material:true}]].each do |name,config,style|
  launch(name,config,style) do |root,shot|
    if shot
      shot.call('grid')
      system("xdotool mousemove --window #{root} 78 155 click 3 mousemove 1490 1050")
      shot.call('actions')
    else
      lib=books.each_with_index.map do |b,i|
        key='%032x'%(i+10)
        path="#{root}/Books/#{key}"
        mkdir_p path
        File.write("#{path}/art.svg",cover(*b))
        system("rsvg-convert #{path}/art.svg -o #{path}/cover.png && convert #{path}/cover.png #{path}/cover.jpg") or raise 'cover'
        now=1730000000000-3600000*i
        {hash:key,format:'EPUB',title:b[0],author:b[1],createdAt:now,updatedAt:now,downloadedAt:now,uploadedAt:now,metadata:{title:b[0]},pageCount:224+i*14,progress:([0,2,3,6,8].include?(i) ? [65+i*21,230+i*12] : nil)}
      end
      File.write("#{root}/library.json",lib.to_json)
    end
  end
end
[['sepia',{themeColor:'sepia'},{liquidGlass:true}],['night',{themeMode:'dark',themeColor:'nord'},{liquidGlass:true}],['day',{themeColor:'default'},{material:true}]].each do |name,config,style|
  launch(name,config,style,File.expand_path('core/tests/data/sample-alice.epub')) do |id,shot|
    next unless shot
    system('xdotool key --delay 750 alt+Right alt+Right')
    sleep 2
    shot.call('chapter')
    system("xdotool mousemove --window #{id} 60 332 mousedown 1 sleep 0.2 mousemove --window #{id} 400 391 sleep 0.2 mouseup 1 mousemove 1490 1050")
    shot.call('mark')
    system('xdotool key Escape')
    sleep 1
    system("xdotool mousemove --window #{id} 251 390 click 1 mousemove 1490 1050")
    shot.call('controls')
    system('xdotool key Escape key Right')
    shot.call('next')
  end
end
