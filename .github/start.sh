#!/bin/bash
# start.sh APP: starts the app, sees that it goes on, has a second one hand it a book, and takes pictures of the screen.
app=$1 log=$RUNNER_TEMP/start.log
export READEST_NATIVE_HOME=$RUNNER_TEMP/home RUST_BACKTRACE=1
picture() {
    if [ "$RUNNER_OS" = macOS ]; then screencapture -x "$1"; else
        powershell -Command "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; \$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; \$i = New-Object System.Drawing.Bitmap \$b.Width, \$b.Height; [System.Drawing.Graphics]::FromImage(\$i).CopyFromScreen(\$b.Location, [System.Drawing.Point]::Empty, \$b.Size); \$i.Save(\"\$pwd/$1\")"
    fi
}
export READEST_NATIVE_TIMES=1
"$app" >"$log" 2>&1 & first=$!
sleep 15; picture started.png
kill -0 $first 2>/dev/null || { wait $first; echo "It ended with $?:"; cat "$log"; exit 1; }
"$app" "$PWD/core/tests/data/sample-alice.epub" || { echo "A second one ended with $?"; cat "$log"; exit 1; }
sleep 10; picture started-book.png
cat "$log"
kill -0 $first 2>/dev/null || { echo "It ended with a book"; exit 1; }
kill $first
