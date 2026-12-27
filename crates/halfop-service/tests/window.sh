#!/bin/sh
# Plays the window, and notes how it was started.
echo "$*|$XDG_ACTIVATION_TOKEN" > "${0%/*}/opened"
