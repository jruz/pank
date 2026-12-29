set working-directory := '..'

run:
    sandbox --publish 127.0.0.1:4321:4321 -- bun ui-mockup/server.js
