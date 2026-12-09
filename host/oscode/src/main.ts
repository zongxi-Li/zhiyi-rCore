import { createApp } from 'vue'
import App from './App.vue'
import ElIcon from './platform/ElIcon.vue'
import './theme.css'

createApp(App).component('ElIcon', ElIcon).mount('#app')
